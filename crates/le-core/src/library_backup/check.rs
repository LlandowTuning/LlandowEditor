//! Checking a backup: every file the manifest lists is read and its SHA-256
//! compared with the one written down when it was copied.

use super::*;

/// What a check of the whole backup found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CheckReport {
    /// When the check finished (UTC).
    pub at: String,
    /// How many files of `current/` were listed.
    pub files: usize,
    pub projects: usize,
    /// Listed files whose bytes are no longer what was copied.
    pub damaged: Vec<String>,
    /// Listed files that are not there.
    pub missing: Vec<String>,
    /// Files in history whose bytes are no longer what was moved there.
    pub history_damaged: Vec<String>,
}

impl CheckReport {
    pub fn good(&self) -> bool {
        self.damaged.is_empty() && self.missing.is_empty() && self.history_damaged.is_empty()
    }
}

/// How one listed file reads now.
enum Reads {
    AsListed,
    Changed,
    Missing,
}

fn read_listed(base: &Path, rel: &str, size: u64, sha256: &str, buffer: &mut [u8], progress: &Progress) -> Result<Reads, Error> {
    let (path, meta) = match plain_file(base, rel) {
        Ok(Some(found)) => found,
        Ok(None) => return Ok(Reads::Missing),
        // A link or a folder where the file should be is not the file.
        Err(_) => return Ok(Reads::Changed),
    };
    if meta.len() != size {
        return Ok(Reads::Changed);
    }
    let Ok(file) = File::open(&path) else { return Ok(Reads::Changed) };
    match hash_file(file, buffer, progress) {
        Ok((_, got)) if got == sha256 => Ok(Reads::AsListed),
        Ok(_) | Err(HashStop::Unreadable) => Ok(Reads::Changed),
        Err(HashStop::Cancelled) => Err(Error::Cancelled),
    }
}

/// Check the backup in `backup`. A file that is damaged or missing is named,
/// and its project is marked as not whole, so that the next run compares its
/// bytes and copies it again (the damaged copy then goes to history) and a
/// restore before that says so. The file's record stays: it is what the file
/// should be. Stopping a check changes nothing.
pub fn check(backup: &Path, progress: &Progress) -> Result<CheckReport, Error> {
    let mut opened = open(backup, Use::Existing)?;
    let mut report = CheckReport { files: opened.manifest.files.len(), projects: opened.manifest.projects().len(), ..Default::default() };
    let history_files: usize = opened.manifest.history.iter().map(|run| run.files.len()).sum();
    progress.set_total(report.files + history_files);
    let mut buffer = vec![0u8; 1 << 20];
    let current = opened.root.join(CURRENT);
    let mut not_whole = BTreeSet::new();
    for (rel, record) in &opened.manifest.files {
        progress.working_on(project_of(rel).unwrap_or(rel.as_str()));
        match read_listed(&current, rel, record.size, &record.sha256, &mut buffer, progress)? {
            Reads::AsListed => {}
            Reads::Changed => {
                report.damaged.push(rel.clone());
                not_whole.insert(project_of(rel).unwrap_or(rel.as_str()).to_owned());
            }
            Reads::Missing => {
                report.missing.push(rel.clone());
                not_whole.insert(project_of(rel).unwrap_or(rel.as_str()).to_owned());
            }
        }
        progress.file_done();
    }
    let history = opened.root.join(HISTORY);
    for run in &opened.manifest.history {
        progress.working_on("History");
        for file in &run.files {
            progress.file_done();
            // One with no hash was never in a manifest; one that is gone was cleared by hand.
            let (Some(sha256), true) = (&file.sha256, safe_name(&run.run)) else { continue };
            if let Reads::Changed = read_listed(&history.join(&run.run), &file.path, file.size, sha256, &mut buffer, progress)? {
                report.history_damaged.push(format!("{}/{}", run.run, file.path));
            }
        }
    }
    opened.manifest.unsettled.extend(not_whole);
    report.at = fsio::now_utc();
    opened.manifest.last_check =
        Some(CheckRecord { at: report.at.clone(), files: report.files, damaged: report.damaged.len(), missing: report.missing.len() });
    opened.save()?;
    Ok(report)
}
