//! Project recordings are normal, portable attachment files. Their tested
//! binary is a saved version and memory identified by the digest of its
//! rebuilt bytes. A working draft is never a substitute for those bytes.
use super::*;
use crate::project::{VERSIONS, fsio::read_confined};

pub const PROJECT_LOG: &str = "projectLog";

/// Cheap summary for the project browser. Full precision stays in the .ltlog.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LogInfo {
    pub original_name: String,
    pub format: String,
    pub duration_ms: u64,
    pub channels: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_utc_ms: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectLog {
    pub info: LogInfo,
    pub element_id: String,
    pub binary_sha256: String,
}

impl Attachment {
    pub fn is_project_log(&self) -> bool {
        self.kind == PROJECT_LOG && self.log.is_some()
    }

    pub(super) fn check_log(&self) -> Result<(), String> {
        if self.kind != PROJECT_LOG {
            return if self.log.is_some() { Err("recording metadata on an unrelated linked file".into()) } else { Ok(()) };
        }
        let Some(log) = &self.log else { return Err("missing recording metadata".into()) };
        let digest = |s: &str| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit());
        if self.version_id.is_none() || !is_safe_id(&log.element_id) || !digest(&log.binary_sha256) {
            return Err("missing or invalid tested binary details".into());
        }
        if !self.file_name.ends_with(".ltlog")
            || !(1..=MAX_ATTACHMENT_BYTES).contains(&self.length)
            || !digest(&self.sha256)
            || self.conversion.is_some()
            || self.pack_id.is_some()
        {
            return Err("invalid project recording file details".into());
        }
        let info = &log.info;
        if check_file_name(&info.original_name).is_err()
            || info.format.trim().is_empty()
            || info.format.len() > 1024
            || info.format.chars().any(char::is_control)
            || info.channels == 0
        {
            return Err("invalid recording name, format or channel count".into());
        }
        Ok(())
    }

    fn same_run(&self, other: &Self) -> bool {
        self.version_id == other.version_id
            && self.sha256 == other.sha256
            && self
                .log
                .as_ref()
                .zip(other.log.as_ref())
                .is_some_and(|(a, b)| a.element_id == b.element_id && a.binary_sha256 == b.binary_sha256)
    }
}

/// Verify an entry from the project browser without acquiring a writer lock.
pub fn verified_log_path(root: &Path, attachment: &Attachment) -> Result<PathBuf, Error> {
    Project::open_read_only(root)?.verified_log_path(attachment)
}

impl Project {
    // Compare the exact row the user selected, not just its attachment ID.
    fn registered_log<'a>(&self, attachment: &'a Attachment) -> Result<&'a ProjectLog, Error> {
        let stale = || Error::ExternalChange(self.root.join(ATTACHMENTS));
        let log = attachment.log.as_ref().ok_or_else(stale)?;
        if !self.attachments()?.contains(attachment) {
            return Err(stale());
        }
        Ok(log)
    }

    pub(in crate::project) fn tested_binary(&self, version: &str, element: &str, expected: &str) -> Result<usize, Error> {
        self.check_unchanged(VERSIONS)?;
        let index = self
            .manifest
            .elements
            .iter()
            .position(|e| e.element_id == element)
            .ok_or_else(|| Error::VersionRefused("The tested memory is missing. Check the log association.".into()))?;
        let bytes = self.rebuild_version(version, index)?;
        if sha256_hex(&bytes) != expected {
            return Err(Error::VersionRefused(
                "The saved binary has changed. Check the tested version and memory before linking this log.".into(),
            ));
        }
        Ok(index)
    }

    /// Verify the current association and return the tested memory index.
    pub fn verify_log_target(&self, attachment: &Attachment) -> Result<usize, Error> {
        let log = self.registered_log(attachment)?;
        self.tested_binary(attachment.version_id.as_deref().unwrap_or_default(), &log.element_id, &log.binary_sha256)
    }

    fn checked_recording(&self, attachment: &Attachment) -> Result<(PathBuf, Vec<u8>), Error> {
        let path = self.attachment_path(attachment)?;
        let bytes = read_confined(self.root(), &path, attachment.length).map_err(io_at(&path))?;
        if bytes.len() as u64 != attachment.length || sha256_hex(&bytes) != attachment.sha256 {
            return Err(Error::Invalid { path, reason: "The recording no longer matches its saved length and SHA-256.".into() });
        }
        Ok((path, bytes))
    }

    /// Read the registered recording, even after its binary changed. Use
    /// verify_log_target before treating it as evidence for that binary.
    pub fn read_log(&self, attachment: &Attachment) -> Result<Vec<u8>, Error> {
        self.registered_log(attachment)?;
        self.checked_recording(attachment).map(|(_, bytes)| bytes)
    }

    /// Verify both the recording and the exact saved image before opening them.
    pub fn verified_log_path(&self, attachment: &Attachment) -> Result<PathBuf, Error> {
        self.verify_log_target(attachment)?;
        self.checked_recording(attachment).map(|(path, _)| path)
    }

    /// Store the caller's encoded native recording, even if the original file
    /// has since moved. Only the converted recording is copied to the project.
    pub fn attach_log_checked(
        &mut self,
        version: &str,
        element_id: &str,
        expected_sha256: &str,
        info: LogInfo,
        bytes: &[u8],
    ) -> Result<Attachment, Error> {
        self.ensure_writable()?;
        self.tested_binary(version, element_id, expected_sha256)?;
        if bytes.is_empty() || bytes.len() as u64 > MAX_ATTACHMENT_BYTES {
            return Err(Error::VersionRefused("A project log must contain data and fit within 256 MiB.".into()));
        }
        let stem = Path::new(&info.original_name).file_stem().and_then(|s| s.to_str()).unwrap_or("Recording");
        // Leave room for the extension even after UTF-8 truncation.
        let mut stem = safe_file_name(stem).chars().take(100).collect::<String>();
        while stem.len() + ".ltlog".len() + 1 > crate::limits::MAX_FILE_NAME_BYTES {
            stem.pop();
        }
        let attachment = Attachment {
            attachment_id: new_id(),
            version_id: Some(version.to_owned()),
            file_name: safe_file_name(&format!("{stem}.ltlog")),
            source: info.original_name.clone(),
            added_at: now_utc(),
            length: bytes.len() as u64,
            sha256: sha256_hex(bytes),
            kind: PROJECT_LOG.into(),
            pack_id: None,
            conversion: None,
            log: Some(ProjectLog { info, element_id: element_id.to_owned(), binary_sha256: expected_sha256.to_owned() }),
        };
        attachment.check().map_err(|reason| Error::Invalid { path: self.root.join(ATTACHMENTS), reason })?;
        if let Some(held) = self.attachments()?.into_iter().find(|a| a.same_run(&attachment)) {
            self.checked_recording(&held)?;
            return Ok(held);
        }
        self.publish_attachment(attachment, bytes)
    }

    /// Explicitly correct the tested binary, keeping the recording intact. The
    /// previous binary may have been overwritten since the run was added.
    pub fn reassign_log_checked(
        &mut self,
        attachment: &Attachment,
        version: &str,
        element_id: &str,
        expected_sha256: &str,
    ) -> Result<Attachment, Error> {
        self.ensure_writable()?;
        self.tested_binary(version, element_id, expected_sha256)?;
        self.read_log(attachment)?;
        let path = self.root.join(ATTACHMENTS);
        self.update_attachments(|list| {
            let i = list.attachments.iter().position(|a| a == attachment).ok_or_else(|| Error::ExternalChange(path.clone()))?;
            let mut next = attachment.clone();
            let log = next.log.as_mut().ok_or(Error::ExternalChange(path))?;
            next.version_id = Some(version.to_owned());
            log.element_id = element_id.to_owned();
            log.binary_sha256 = expected_sha256.to_owned();
            if list.attachments.iter().any(|a| a.attachment_id != next.attachment_id && a.same_run(&next)) {
                return Err(Error::VersionRefused("This recording is already linked to that saved binary.".into()));
            }
            list.attachments[i] = next.clone();
            Ok(next)
        })
    }
}

#[cfg(test)]
mod tests;
