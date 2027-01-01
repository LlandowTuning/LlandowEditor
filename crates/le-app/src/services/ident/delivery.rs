//! Persist lookup answers against their original source, then tell the queue
//! which targets need a local write retry. A service reply alone is not a save.

use super::*;
use le_core::project::{MANIFEST, Manifest, VERSIONS, VersionsFile};

#[derive(Debug, Default)]
pub struct Delivered {
    /// For the title bar, when the open project was the target.
    pub note: Option<String>,
    pub cpu_changed: bool,
    pub saved: bool,
    /// A transient failure keeps these targets in the durable queue.
    pub retry: Option<String>,
    retry_targets: Vec<Target>,
}

impl Delivered {
    fn deferred(entry: &Entry, is_open: bool, why: String) -> Self {
        Self {
            note: is_open.then(|| format!("ECU identification not saved yet: {why}")),
            retry: Some(why),
            retry_targets: entry.targets.clone(),
            ..Default::default()
        }
    }

    pub fn acknowledge(&self, queue: &mut Queue, finished: Finished) {
        let retry = self.retry.as_deref().map(|why| (self.retry_targets.as_slice(), why));
        queue.acknowledge(finished, retry);
    }
}

/// Both identity files refer to the first element. The first import is
/// immutable even when the comparison's Original marker moves.
pub(super) fn matches_source(entry: &Entry, target: &Target, manifest: &Manifest, versions: &VersionsFile) -> bool {
    let Some(element) = manifest.elements.first() else { return false };
    if manifest.project_id != entry.project_id || element.element_id != entry.element_id || element.length != entry.length {
        return false;
    }
    match target {
        Target::Project => element.sha256.eq_ignore_ascii_case(&entry.sha256),
        Target::Version { version_id } => versions
            .version(version_id)
            .and_then(|v| v.elements.get(&entry.element_id))
            .is_some_and(|h| h.length == entry.length && h.sha256.eq_ignore_ascii_case(&entry.sha256)),
    }
}

/// The open window may still hold a project whose directory was replaced
/// during the lookup. Read only the metadata needed for this answer.
fn metadata<T: serde::de::DeserializeOwned>(entry: &Entry, name: &str) -> Result<T, String> {
    let path = entry.project_root.join(name);
    let bytes = le_core::project::fsio::read_confined(&entry.project_root, &path, le_core::limits::MAX_PROJECT_JSON_BYTES)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// The owning window lends its writer. A closed project can be reopened
/// briefly. If another writer holds it, retain the request for retry.
pub fn deliver(open: Option<&mut Project>, finished: &Finished) -> Delivered {
    let entry = &finished.entry;
    let open = open.filter(|p| p.manifest().project_id == entry.project_id && p.root() == entry.project_root);
    let is_open = open.is_some();
    let dropped =
        |why: &str| Delivered { note: is_open.then(|| format!("queued ECU identification dropped: {why}")), ..Default::default() };
    let outcome = match &finished.result {
        Ok(o) => o,
        Err(why) => return dropped(why),
    };
    let manifest = match metadata::<Manifest>(entry, MANIFEST) {
        Ok(m) if m.project_id != entry.project_id => return dropped("another project is in that folder now"),
        Ok(m) => m,
        Err(e) => return Delivered::deferred(entry, is_open, e),
    };
    let mut other;
    let project = if let Some(p) = open {
        p
    } else {
        other = match Project::open(&entry.project_root) {
            Ok(p) => p,
            Err(e) => return Delivered::deferred(entry, false, e.to_string()),
        };
        &mut other
    };
    if project.manifest().project_id != entry.project_id {
        return dropped("another project is in that folder now");
    }
    if !project.is_writable() {
        return Delivered::deferred(entry, is_open, "the project is read-only or in use by another window".into());
    }
    let disk_versions;
    let versions = if is_open && entry.targets.iter().any(|t| matches!(t, Target::Version { .. })) {
        disk_versions = match metadata::<VersionsFile>(entry, VERSIONS) {
            Ok(v) => v,
            Err(e) => return Delivered::deferred(entry, true, e),
        };
        &disk_versions
    } else {
        project.versions()
    };
    // A single lookup may supply both the first import and other versions.
    // An obsolete or deleted version must not discard another target's answer.
    let current: Vec<_> = entry
        .targets
        .iter()
        .filter(|target| {
            matches_source(entry, target, &manifest, versions) && matches_source(entry, target, project.manifest(), project.versions())
        })
        .collect();
    let before = project.manifest().cpu_profile.clone();
    let mut delivered = Delivered::default();
    let mut notes = Vec::new();
    if current.len() < entry.targets.len() {
        notes.push("Skipped an ECU identification for a deleted or changed source.".into());
    }
    for target in current {
        let result = match target {
            Target::Project => apply(project, outcome).map(|()| describe(outcome)).map_err(|e| e.to_string()),
            Target::Version { version_id } => apply_version(project, version_id, outcome).map(|mismatch| {
                let name = project.version(version_id).map_or(version_id.as_str(), |v| v.name.as_str());
                format!("version \u{201c}{name}\u{201d}: {}", mismatch.unwrap_or_else(|| describe(outcome)))
            }),
        };
        match result {
            Ok(note) => {
                delivered.saved = true;
                notes.push(note);
            }
            Err(why) => {
                notes.push(format!("ECU identification not saved yet: {why}"));
                delivered.retry = Some(why);
                delivered.retry_targets.push(target.clone());
            }
        }
    }
    delivered.cpu_changed = is_open && project.manifest().cpu_profile != before;
    delivered.note = is_open.then(|| notes.join("; "));
    delivered
}
