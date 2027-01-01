//! Linked files (SPEC3 UX-12, UX-20): logs,
//! notes, dyno sheets and the like, copied into the project so they travel
//! with it. Each belongs to one version or, with no version, to the project.
//!
//! - The list is `attachments/attachments.json`.
//! - Each file is `attachments/<attachmentId>/<file name>`, keeping its name
//!   so it opens in the program its extension belongs to.
//! - Adding copies the file first and lists it after; removing unlists it
//!   first and deletes the copy after. A crash can leave an unlisted copy,
//!   never a listed file that is missing.
//! - **The list is untrusted.** `attachmentId` and `fileName` become a path, so
//!   they are checked when `attachments.json` is read ([`Attachment::check`]):
//!   a list with one entry that breaks the rule is refused whole, and nothing
//!   in it is listed, opened, copied or deleted. The path is built only through
//!   [`Project::attachment_path`], which checks again and confirms the result
//!   lies inside `attachments/` without a link leading out.

mod logs;
pub use logs::{LogInfo, PROJECT_LOG, ProjectLog, verified_log_path};

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::fsio::{atomic_write, is_inside, now_utc, sha256_hex};
use super::versions::read_side_file;
use super::{Error, Project, check_file_name, io_at, is_reserved_device_name, is_safe_id, new_id};

/// The list of linked files, relative to the project folder.
pub const ATTACHMENTS: &str = "attachments/attachments.json";
/// The schema the list is written in, whatever it holds.
pub const ATTACHMENTS_SCHEMA_VERSION: u32 = 2;
/// The oldest schema of the list that is read. LlandowEditor 0.0.11 writes 1
/// while no recording is listed: the same list, without recordings. Raise
/// this to refuse those lists; the project then opens without its linked files.
pub const OLDEST_ATTACHMENTS_READ: u32 = 1;
/// The folder the copies are kept in.
pub const ATTACHMENTS_DIR: &str = "attachments";
/// Larger files are refused: a project is meant to be copied around.
pub const MAX_ATTACHMENT_BYTES: u64 = crate::limits::MAX_ATTACHMENT_BYTES;

/// One linked file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub attachment_id: String,
    /// `None`: linked to the project, not to one version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
    /// The name it is stored and shown under.
    pub file_name: String,
    /// Where it was copied from, as given.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    pub added_at: String,
    pub length: u64,
    pub sha256: String,
    /// What the file is: empty for a file the user linked, [`MAP_LIST`] for
    /// a map list file whose maps were imported (kept as it was, to export).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// For a map list file: the pack its maps went into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_id: Option<String>,
    /// For a [`CONVERTED_FILE`]: which provider turned it into the binary of
    /// the version it is linked to, and what it said about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversion: Option<crate::provenance::Conversion>,
    /// Native recording metadata. The version ID above identifies the tested version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<ProjectLog>,
}

/// [`Attachment::kind`] of an imported map list file.
pub const MAP_LIST: &str = "mapList";
/// [`Attachment::kind`] of a file a provider converted into the binary of a
/// project or version: the original, kept as it was.
pub const CONVERTED_FILE: &str = "convertedFile";

impl Attachment {
    pub fn is_map_list(&self) -> bool {
        self.kind == MAP_LIST
    }

    /// Whether the two values that make the path are what the format allows:
    /// `attachmentId` a safe identifier, `fileName` one plain file name
    /// ([`check_file_name`]), and the other identifiers safe too. `Err` says
    /// what is wrong, for the message that refuses the file.
    pub fn check(&self) -> Result<(), String> {
        if !is_safe_id(&self.attachment_id) {
            return Err(format!("attachmentId {:?} is not a safe identifier", self.attachment_id));
        }
        if let Err(why) = check_file_name(&self.file_name) {
            return Err(format!("fileName {:?} is not one plain file name: {why}", self.file_name));
        }
        if let Some(v) = &self.version_id
            && !is_safe_id(v)
        {
            return Err(format!("versionId {v:?} is not a safe identifier"));
        }
        if let Some(p) = &self.pack_id
            && !is_safe_id(p)
        {
            return Err(format!("packId {p:?} is not a safe identifier"));
        }
        self.check_log()
    }

    /// The copy, relative to the project folder, with `/` between the parts.
    /// Refused (with the reason) for an entry that breaks [`Attachment::check`].
    pub fn relative_path(&self) -> Result<String, String> {
        self.check()?;
        Ok(format!("{ATTACHMENTS_DIR}/{}/{}", self.attachment_id, self.file_name))
    }
}

/// The list as it is read: every entry is checked, and a list with an entry
/// that breaks [`Attachment::check`], repeats an `attachmentId` or is longer
/// than [`crate::limits::MAX_ATTACHMENTS`] is refused whole.
fn checked_list<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Attachment>, D::Error> {
    use serde::de::Error as _;
    let list = Vec::<Attachment>::deserialize(d)?;
    if list.len() > crate::limits::MAX_ATTACHMENTS {
        return Err(D::Error::custom(format!(
            "{} linked files is more than the {} a project may have",
            list.len(),
            crate::limits::MAX_ATTACHMENTS
        )));
    }
    let mut seen = std::collections::BTreeSet::new();
    for (i, a) in list.iter().enumerate() {
        a.check().map_err(|why| D::Error::custom(format!("linked file {} is refused: {why}", i + 1)))?;
        if !seen.insert(a.attachment_id.as_str()) {
            return Err(D::Error::custom(format!("linked file {} repeats attachmentId {:?}", i + 1, a.attachment_id)));
        }
    }
    Ok(list)
}

/// `attachments/attachments.json`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentsFile {
    pub schema_version: u32,
    #[serde(default, deserialize_with = "checked_list")]
    pub attachments: Vec<Attachment>,
}

impl Default for AttachmentsFile {
    fn default() -> Self {
        Self { schema_version: ATTACHMENTS_SCHEMA_VERSION, attachments: Vec::new() }
    }
}

/// A file name safe on every system we run on: no folders, none of the
/// characters Windows refuses, not empty, not too long.
pub fn safe_file_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let cleaned = cleaned.trim().trim_matches('.').trim().to_string();
    let mut out = if cleaned.is_empty() { "attachment".to_string() } else { cleaned };
    if out.chars().count() > 120 {
        // Keep the extension, so the file still opens in its program.
        let ext = Path::new(&out).extension().map(|e| e.to_string_lossy().chars().take(16).collect::<String>());
        out = out.chars().take(100).collect();
        if let Some(ext) = ext {
            out = format!("{out}.{ext}");
        }
    }
    // What the reader will accept: no trailing dot or space after cutting, no
    // name that is a Windows device, and always under 255 bytes.
    out = out.trim_end_matches(['.', ' ']).to_string();
    if is_reserved_device_name(&out) {
        out = format!("_{out}");
    }
    if out.starts_with("..") {
        out = out.trim_start_matches('.').to_string();
    }
    while out.len() > crate::limits::MAX_FILE_NAME_BYTES {
        out.pop();
    }
    if check_file_name(&out).is_err() {
        out = "attachment".to_string();
    }
    out
}

/// The linked files of the project at `root`, without opening it (the
/// project browser reads this). Unreadable means none.
pub fn read_attachments(root: &Path) -> Vec<Attachment> {
    read_side_file::<AttachmentsFile>(root, ATTACHMENTS).map(|(f, _)| f.attachments).unwrap_or_default()
}

impl Project {
    /// Every linked file, in the order they were added.
    pub fn attachments(&self) -> Result<Vec<Attachment>, Error> {
        self.side_file::<AttachmentsFile>(ATTACHMENTS).map(|f| f.attachments)
    }

    /// Where a linked file's copy is, to open it or save it elsewhere. The
    /// entry is checked again ([`Attachment::check`]) and the path must lie
    /// inside `attachments/` of this project with no link leading out of it,
    /// else this is an error and no path is given: a caller never gets a path
    /// it could open or delete outside the project.
    pub fn attachment_path(&self, attachment: &Attachment) -> Result<PathBuf, Error> {
        let folder = self.root.join(ATTACHMENTS_DIR);
        let refuse = |reason: String| Error::Invalid { path: folder.join(&attachment.attachment_id), reason };
        attachment.check().map_err(&refuse)?;
        let path = folder.join(&attachment.attachment_id).join(&attachment.file_name);
        if !is_inside(&self.root, &folder) || !is_inside(&folder, &path) {
            return Err(refuse("the linked file leads out of the project folder".into()));
        }
        if let Ok(meta) = fs::symlink_metadata(&path)
            && (meta.file_type().is_symlink() || !meta.is_file())
        {
            return Err(refuse("the linked file is a link or a folder, not a plain file".into()));
        }
        Ok(path)
    }

    /// Copy `source` into the project and link it to `version_id`, or to
    /// the project with `None`.
    pub fn attach_file(&mut self, version_id: Option<&str>, source: &Path) -> Result<Attachment, Error> {
        self.attach_as(version_id, source, "", None, None)
    }

    /// Keep a copy of a map list file whose maps went into `pack_id`, so it
    /// can be exported as it was. The same file (by content) already kept for
    /// that pack is not copied again: the one held is returned.
    pub fn keep_map_list(&mut self, source: &Path, pack_id: &str) -> Result<Attachment, Error> {
        let bytes = fs::read(source).map_err(io_at(source))?;
        self.keep_map_list_bytes(source, pack_id, &bytes)
    }

    /// Keep the exact input reviewed by the user, even if the source path has since changed.
    pub fn keep_map_list_bytes(&mut self, source: &Path, pack_id: &str, bytes: &[u8]) -> Result<Attachment, Error> {
        if !self.is_writable() || bytes.len() as u64 > MAX_ATTACHMENT_BYTES {
            return Err(Error::Invalid { path: source.into(), reason: "Cannot keep the map list in this project".into() });
        }
        let sha = sha256_hex(bytes);
        if let Some(held) =
            self.attachments()?.into_iter().find(|a| a.is_map_list() && a.sha256 == sha && a.pack_id.as_deref() == Some(pack_id))
        {
            return Ok(held);
        }
        self.store_attachment(None, source, MAP_LIST, Some(pack_id), None, bytes)
    }

    /// Keep the original of a file that a provider converted into the binary of
    /// `version_id`, with who converted it. The copy is the file as it was.
    pub fn keep_converted_file(
        &mut self,
        version_id: &str,
        source: &Path,
        conversion: crate::provenance::Conversion,
    ) -> Result<Attachment, Error> {
        self.attach_as(Some(version_id), source, CONVERTED_FILE, None, Some(conversion))
    }

    /// Keep the exact reviewed input even when the source path has since changed.
    pub fn keep_converted_bytes(
        &mut self,
        version: &str,
        source: &Path,
        conversion: crate::provenance::Conversion,
        bytes: &[u8],
    ) -> Result<Attachment, Error> {
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        if self.versions.version(version).is_none() {
            return Err(Error::UnknownVersion(version.to_string()));
        }
        if bytes.len() as u64 > MAX_ATTACHMENT_BYTES {
            return Err(Error::Invalid { path: source.into(), reason: "The source exceeds the attachment limit.".into() });
        }
        self.store_attachment(Some(version), source, CONVERTED_FILE, None, Some(conversion), bytes)
    }

    fn attach_as(
        &mut self,
        version_id: Option<&str>,
        source: &Path,
        kind: &str,
        pack_id: Option<&str>,
        conversion: Option<crate::provenance::Conversion>,
    ) -> Result<Attachment, Error> {
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        if let Some(v) = version_id
            && self.versions.version(v).is_none()
        {
            return Err(Error::UnknownVersion(v.to_string()));
        }
        let meta = fs::metadata(source).map_err(io_at(source))?;
        if !meta.is_file() {
            return Err(Error::Invalid { path: source.to_path_buf(), reason: "not a file".into() });
        }
        if meta.len() > MAX_ATTACHMENT_BYTES {
            return Err(Error::Invalid {
                path: source.to_path_buf(),
                reason: format!("{} bytes; linked files are limited to 256 MiB", meta.len()),
            });
        }
        let bytes = fs::read(source).map_err(io_at(source))?;
        self.store_attachment(version_id, source, kind, pack_id, conversion, &bytes)
    }

    fn store_attachment(
        &mut self,
        version_id: Option<&str>,
        source: &Path,
        kind: &str,
        pack_id: Option<&str>,
        conversion: Option<crate::provenance::Conversion>,
        bytes: &[u8],
    ) -> Result<Attachment, Error> {
        let file_name = safe_file_name(&source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let attachment = Attachment {
            attachment_id: new_id(),
            version_id: version_id.map(str::to_string),
            file_name,
            source: source.display().to_string(),
            added_at: now_utc(),
            length: bytes.len() as u64,
            sha256: sha256_hex(bytes),
            kind: kind.to_string(),
            pack_id: pack_id.map(str::to_string),
            conversion,
            log: None,
        };
        self.publish_attachment(attachment, bytes)
    }

    fn publish_attachment(&mut self, attachment: Attachment, bytes: &[u8]) -> Result<Attachment, Error> {
        let copy = self.attachment_path(&attachment)?;
        let dir = copy.parent().expect("inside attachments/").to_path_buf();
        fs::create_dir_all(&dir).map_err(io_at(&dir))?;
        if !is_inside(&self.root, &copy) || !is_inside(&self.root.join(ATTACHMENTS_DIR), &copy) {
            return Err(Error::Invalid { path: copy, reason: "the attachments folder leads out of the project folder".into() });
        }
        if let Err(e) = atomic_write(&copy, bytes) {
            let _ = fs::remove_dir_all(&dir);
            return Err(Error::Io { path: copy, source: e });
        }
        let listed = attachment.clone();
        let result = self.update_attachments(move |f| {
            if f.attachments.len() >= crate::limits::MAX_ATTACHMENTS {
                return Err(Error::VersionRefused("This project has reached its linked file limit.".into()));
            }
            f.attachments.push(listed);
            Ok(())
        });
        if let Err(e) = result {
            let _ = fs::remove_dir_all(&dir);
            return Err(e);
        }
        Ok(attachment)
    }

    /// Change the list and write it, in the current schema whatever it was read in.
    fn update_attachments<R>(&mut self, change: impl FnOnce(&mut AttachmentsFile) -> Result<R, Error>) -> Result<R, Error> {
        self.update_side_file(ATTACHMENTS, |f: &mut AttachmentsFile| {
            f.schema_version = ATTACHMENTS_SCHEMA_VERSION;
            change(f)
        })
    }

    /// Unlist a linked file and delete the project's copy of it. The file
    /// it was copied from is not touched.
    pub fn remove_attachment(&mut self, attachment_id: &str) -> Result<(), Error> {
        let removed = self.update_attachments(|f| {
            let found = f.attachments.iter().position(|a| a.attachment_id == attachment_id);
            Ok(found.map(|i| f.attachments.remove(i)))
        })?;
        let Some(a) = removed else {
            return Err(Error::Invalid { path: self.root.join(ATTACHMENTS), reason: format!("no linked file {attachment_id}") });
        };
        // Only the copy we made, then its folder if that left it empty. The
        // list was checked when it was read; the path is checked again, and a
        // path that fails is not touched.
        let Ok(copy) = self.attachment_path(&a) else { return Ok(()) };
        let _ = fs::remove_file(&copy);
        if let Some(dir) = copy.parent() {
            let _ = fs::remove_dir(dir);
        }
        Ok(())
    }
}
