//! A version marked "Finished (locked)", and the one rule that says which
//! saved versions may not be replaced or removed: the first import, the
//! version marked Original and a locked version.
//!
//! The lock is the version's State text: the reserved value [`LOCKED_STATE`].
//! No file gains a field for it. An editor that does not know the lock shows
//! it as the State it is and keeps it when it saves. Such an editor does not
//! refuse to overwrite or delete the version, though.

use super::*;

/// The State text that locks a version.
pub const LOCKED_STATE: &str = "Finished (locked)";

/// Whether a State text is the locking one. Spaces around it and the case of
/// its letters do not matter, so a text typed by hand in an older editor locks too.
pub fn is_locked_state(state: &str) -> bool {
    state.trim().eq_ignore_ascii_case(LOCKED_STATE)
}

/// Why the stored bytes of a saved version may not be replaced or removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Protection {
    FirstImport,
    Original,
    /// Marked "Finished (locked)". Holds the version's name, for the message.
    Locked(String),
}

impl Protection {
    /// What to say when saving over the version is refused.
    pub fn overwrite_refusal(&self) -> String {
        match self {
            Protection::FirstImport => "The first import is protected. Save a new version instead.".into(),
            Protection::Original => "The version marked Original is protected. Save a new version instead.".into(),
            Protection::Locked(name) => format!("“{name}” is finished and locked. Save a new version instead, or unlock it first."),
        }
    }

    /// What to say when deleting the version is refused.
    pub fn delete_refusal(&self) -> String {
        match self {
            Protection::FirstImport => "the first import cannot be deleted (VER-1)".into(),
            Protection::Original => "the version marked Original cannot be deleted; mark another version first".into(),
            Protection::Locked(name) => format!("“{name}” is finished and locked. Unlock it before deleting it."),
        }
    }
}

impl Version {
    /// Marked "Finished (locked)".
    pub fn is_locked(&self) -> bool {
        is_locked_state(&self.state)
    }
}

impl Project {
    /// Why this version's stored bytes may not be replaced or removed, or
    /// `None` when they may. Every command that writes over a saved version or
    /// deletes one asks here first. No disk access.
    pub fn version_protection(&self, version_id: &str) -> Option<Protection> {
        let v = self.versions.version(version_id)?;
        if v.parent_id.is_none() {
            Some(Protection::FirstImport)
        } else if version_id == self.versions.original_version_id {
            Some(Protection::Original)
        } else if v.is_locked() {
            Some(Protection::Locked(v.name.clone()))
        } else {
            None
        }
    }

    /// A change of size rewrites every version at once, so it waits until no
    /// version is locked. Putting a resize back is the same.
    pub(in crate::project) fn ensure_none_locked(&self) -> Result<(), Error> {
        match self.versions.versions.iter().find(|v| v.is_locked()) {
            Some(v) => Err(Error::VersionRefused(format!(
                "“{}” is finished and locked. Changing the size of a memory rewrites every version, so unlock it first.",
                v.name
            ))),
            None => Ok(()),
        }
    }

    /// Mark a version "Finished (locked)": from then on it cannot be saved
    /// over or deleted. Its bytes are not touched. The State it had is replaced.
    pub fn lock_version(&mut self, version_id: &str) -> Result<(), Error> {
        self.set_locked(version_id, true)
    }

    /// Take the lock off again. The State becomes empty.
    pub fn unlock_version(&mut self, version_id: &str) -> Result<(), Error> {
        self.set_locked(version_id, false)
    }

    fn set_locked(&mut self, version_id: &str, locked: bool) -> Result<(), Error> {
        self.ensure_writable()?;
        let mut file = self.versions.clone();
        let v =
            file.versions.iter_mut().find(|v| v.version_id == version_id).ok_or_else(|| Error::UnknownVersion(version_id.to_string()))?;
        if v.is_locked() == locked {
            return Ok(());
        }
        v.state = if locked { LOCKED_STATE.into() } else { String::new() };
        self.write_versions(file)
    }
}

#[cfg(test)]
mod tests;
