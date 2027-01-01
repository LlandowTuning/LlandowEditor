//! Optional references to external power runs. No samples or access details
//! are stored here. A link pins both a remote acquisition and a saved image.
use std::{collections::HashSet, path::Path};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Error, MANIFEST, Manifest, Project, SCHEMA_VERSION, is_safe_id, versions::read_side_file};

/// Preserve the original sidecar name so saved links continue to protect
/// the project versions they reference, even without a run provider.
pub const FILE: &str = "ltdyno-links.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunRef {
    pub id: String,
    pub name: String,
    pub started_utc_ms: i64,
    /// SHA-256 supplied by the history provider, independent of the display name.
    pub fingerprint: String,
}

fn digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

impl RunRef {
    fn guid(&self) -> Option<Uuid> {
        Uuid::try_parse(&self.id).ok().filter(|id| !id.is_nil() && self.id.len() == 36)
    }

    /// Check a newly retrieved acquisition before showing it as a linked run.
    /// A display name can change without changing the acquisition.
    pub fn matches(&self, other: &RunRef) -> bool {
        self.guid().is_some()
            && self.id.eq_ignore_ascii_case(&other.id)
            && self.started_utc_ms == other.started_utc_ms
            && digest(&self.fingerprint)
            && self.fingerprint.eq_ignore_ascii_case(&other.fingerprint)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunLink {
    pub run: RunRef,
    pub version_id: String,
    pub element_id: String,
    pub binary_sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Index {
    schema_version: u32,
    project_id: String,
    links: Vec<RunLink>,
}

impl Default for Index {
    fn default() -> Self {
        Self { schema_version: SCHEMA_VERSION, project_id: String::new(), links: Vec::new() }
    }
}

impl Index {
    fn validate(&self, root: &Path, project_id: &str) -> Result<(), Error> {
        let invalid = |reason: &str| Error::Invalid { path: root.join(FILE), reason: reason.to_owned() };
        if !is_safe_id(project_id) || self.project_id != project_id {
            return Err(invalid("The run links belong to another project."));
        }
        if self.links.len() > crate::limits::MAX_ATTACHMENTS {
            return Err(invalid("Too many power run references."));
        }
        let mut seen = HashSet::new();
        for link in &self.links {
            let run = &link.run;
            if !run.guid().is_some_and(|id| seen.insert(id))
                || !digest(&run.fingerprint)
                || run.name.trim().is_empty()
                || run.name.chars().any(char::is_control)
                || run.name.len() > crate::limits::MAX_NAME_BYTES
                || !is_safe_id(&link.version_id)
                || !is_safe_id(&link.element_id)
                || !digest(&link.binary_sha256)
            {
                return Err(invalid("A power run link is invalid or the same run is listed twice."));
            }
        }
        Ok(())
    }
}

/// Browser metadata only. Reads the saved links without contacting their provider.
pub fn read_links(root: &Path) -> Result<Vec<RunLink>, Error> {
    let (index, found) = read_side_file::<Index>(root, FILE)?;
    if found.is_some() {
        let manifest = super::read_json::<Manifest>(root, MANIFEST, &mut Default::default())?;
        index.validate(root, &manifest.project_id)?;
    }
    Ok(index.links)
}

impl Project {
    pub(super) fn check_dyno_links(&mut self) -> Result<(), Error> {
        let (index, found) = read_side_file::<Index>(&self.root, FILE)?;
        if found.is_some() {
            index.validate(&self.root, &self.manifest.project_id)?;
        }
        self.known.insert(FILE.into(), found);
        Ok(())
    }

    /// Include stale binary associations so they can be corrected or removed.
    pub fn dyno_links(&self) -> Result<Vec<RunLink>, Error> {
        let (index, found) = read_side_file::<Index>(&self.root, FILE)?;
        if found.is_some() {
            index.validate(&self.root, &self.manifest.project_id)?;
        }
        if self.is_writable() && self.known.get(FILE) != Some(&found) {
            return Err(Error::ExternalChange(self.root.join(FILE)));
        }
        Ok(index.links)
    }

    /// Verify the registered association and the actual saved flash bytes.
    /// A live draft cannot supply this evidence.
    pub fn verify_dyno_target(&self, link: &RunLink) -> Result<usize, Error> {
        self.check_unchanged(MANIFEST)?;
        if !self.dyno_links()?.contains(link) {
            return Err(Error::ExternalChange(self.root.join(FILE)));
        }
        self.tested_binary(&link.version_id, &link.element_id, &link.binary_sha256)
    }

    fn edit_dyno_links<R>(&mut self, edit: impl FnOnce(&mut Vec<RunLink>) -> Result<R, Error>) -> Result<R, Error> {
        self.ensure_writable()?;
        self.check_unchanged(MANIFEST)?;
        let id = self.manifest.project_id.clone();
        let root = self.root.clone();
        let new = self.known.get(FILE) == Some(&None);
        self.update_side_file(FILE, |index: &mut Index| {
            if new {
                index.project_id = id.clone();
            }
            index.validate(&root, &id)?;
            let result = edit(&mut index.links)?;
            index.validate(&root, &id)?;
            Ok(result)
        })
    }

    /// Adding an existing association is idempotent. Moving a run requires
    /// the previous row as reviewed by the user.
    pub fn link_dyno_run(&mut self, run: RunRef, version: &str, element: &str, expected_sha256: &str) -> Result<RunLink, Error> {
        self.set_dyno_run(None, run, version, element, expected_sha256)
    }

    pub fn reassign_dyno_run(&mut self, old: &RunLink, version: &str, element: &str, expected_sha256: &str) -> Result<RunLink, Error> {
        self.set_dyno_run(Some(old), old.run.clone(), version, element, expected_sha256)
    }

    fn set_dyno_run(
        &mut self,
        old: Option<&RunLink>,
        run: RunRef,
        version: &str,
        element: &str,
        expected_sha256: &str,
    ) -> Result<RunLink, Error> {
        self.ensure_writable()?;
        self.tested_binary(version, element, expected_sha256)?;
        let next = RunLink { run, version_id: version.into(), element_id: element.into(), binary_sha256: expected_sha256.into() };
        let path = self.root.join(FILE);
        self.edit_dyno_links(|links| {
            if let Some(old) = old {
                let row = links.iter_mut().find(|l| *l == old).ok_or(Error::ExternalChange(path))?;
                *row = next.clone();
            } else if let Some(row) = links.iter().find(|l| l.run.id.eq_ignore_ascii_case(&next.run.id)) {
                if !row.run.matches(&next.run) {
                    return Err(Error::VersionRefused("The recorded run identity has changed. Review the original link.".into()));
                }
                if row.version_id != version || row.element_id != element || row.binary_sha256 != expected_sha256 {
                    return Err(Error::VersionRefused(
                        "This power run is already linked. Review the current association before changing it.".into(),
                    ));
                }
                return Ok(row.clone());
            } else {
                links.push(next.clone());
            }
            Ok(next)
        })
    }

    /// Unlinking works even if a station is offline or the saved binary changed.
    pub fn unlink_dyno_run(&mut self, old: &RunLink) -> Result<(), Error> {
        let path = self.root.join(FILE);
        self.edit_dyno_links(|links| {
            let i = links.iter().position(|l| l == old).ok_or(Error::ExternalChange(path))?;
            links.remove(i);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
