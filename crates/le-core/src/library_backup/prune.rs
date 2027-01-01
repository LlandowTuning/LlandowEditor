//! Clearing old history: the only place this tool deletes anything.
//!
//! It is narrow on purpose. It acts only in a folder that carries the marker
//! (the caller has opened it), only on history runs the manifest lists, and in
//! each of those only on the files the manifest lists. Every folder on the way
//! to a file must be a real folder and the file a plain file: a link is left
//! where it is and named. A folder is removed only once it is empty, so
//! anything a person put into a history folder stays there.

use super::*;

/// What clearing old history removed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub removed_files: usize,
    pub removed_bytes: u64,
    /// History folders that are gone altogether.
    pub runs_cleared: usize,
    /// What was listed or found but not removed, and why.
    pub left_alone: Vec<String>,
}

/// Clear the history of the backup in `backup` that is older than `keep_days`
/// (at least one) before `now`, in seconds since 1970. Refused for a folder
/// without the marker or without a manifest that can be read.
pub fn prune(backup: &Path, keep_days: u32, now: i64) -> Result<PruneReport, Error> {
    let mut opened = open(backup, Use::Existing)?;
    let report = apply(&opened.root, &mut opened.manifest, keep_days, now);
    opened.save()?;
    Ok(report)
}

/// The same for a backup that is already open. The manifest is changed in
/// memory to what is left; the caller saves it.
pub(super) fn apply(root: &Path, manifest: &mut Manifest, keep_days: u32, now: i64) -> PruneReport {
    let mut report = PruneReport::default();
    let cutoff = now.saturating_sub(i64::from(keep_days.max(1)) * DAY);
    let history = root.join(HISTORY);
    if !matches!(kind_of(&history), Ok(Kind::Dir)) {
        // No history folder, or a link in its place: nothing here is touched.
        return report;
    }
    let mut kept = Vec::with_capacity(manifest.history.len());
    for mut run in std::mem::take(&mut manifest.history) {
        // A run whose time cannot be read is never old enough.
        if parse_utc(&run.at).is_none_or(|at| at >= cutoff) {
            kept.push(run);
            continue;
        }
        if !safe_name(&run.run) {
            listed(&mut report.left_alone, format!("“{}” is not the name of a history folder.", run.run));
            kept.push(run);
            continue;
        }
        let dir = history.join(&run.run);
        match kind_of(&dir) {
            Ok(Kind::Dir) => {}
            // Gone already: nothing of it is left to list.
            Ok(Kind::Missing) => continue,
            _ => {
                listed(&mut report.left_alone, format!("history/{} is a link or a file, not a folder.", run.run));
                kept.push(run);
                continue;
            }
        }
        let mut folders = BTreeSet::new();
        run.files.retain(|file| match remove_listed(&dir, &file.path, &mut folders) {
            Ok(removed) => {
                if let Some(size) = removed {
                    report.removed_files += 1;
                    report.removed_bytes += size;
                }
                false
            }
            Err(why) => {
                listed(&mut report.left_alone, format!("history/{}/{}: {why}", run.run, file.path));
                true
            }
        });
        // Deepest first, then the run's own folder. Only an empty folder goes.
        for rel in folders.iter().rev() {
            let folder = join_rel(&dir, rel);
            if matches!(kind_of(&folder), Ok(Kind::Dir)) {
                let _ = fs::remove_dir(&folder);
            }
        }
        let _ = fs::remove_dir(&dir);
        if matches!(kind_of(&dir), Ok(Kind::Missing)) {
            report.runs_cleared += 1;
        } else if run.files.is_empty() {
            listed(&mut report.left_alone, format!("history/{} still holds files the backup did not put there.", run.run));
        } else {
            kept.push(run);
        }
    }
    manifest.history = kept;
    report
}

/// Remove one listed file of a history folder. `Ok(None)` when it was gone
/// already; an error in words when it was left alone. The folders it lay in
/// are added to `folders`.
fn remove_listed(dir: &Path, rel: &str, folders: &mut BTreeSet<String>) -> Result<Option<u64>, String> {
    let Some((path, meta)) = plain_file(dir, rel)? else { return Ok(None) };
    // Of the name itself: should it have become a link in this instant, the link goes and not what it points at.
    fs::remove_file(&path).map_err(|e| e.to_string())?;
    let mut parent = parent_rel(rel);
    while !parent.is_empty() {
        folders.insert(parent.to_owned());
        parent = parent_rel(parent);
    }
    Ok(Some(meta.len()))
}
