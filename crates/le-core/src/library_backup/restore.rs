//! Restoring from a backup. Nothing where the restore writes is replaced or
//! deleted: a project is built in a folder of its own and given its name only
//! when that name is free, and when it is taken the restored copy gets another
//! name beside it. Every file is compared with its SHA-256 in the manifest as
//! it is copied; one that does not match is left out and named.

use super::*;

/// What to restore.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    /// Every project and every file outside the projects.
    Everything,
    /// These projects, by their paths in the backup.
    Projects(Vec<String>),
}

/// Where to restore to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    /// A folder that does not exist yet, or is empty.
    NewFolder(PathBuf),
    /// A projects folder in use. What it holds stays as it is.
    Library(PathBuf),
}

/// What a restore did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestoreReport {
    pub into: PathBuf,
    /// Each restored project: its path in the backup, and the folder it is in now.
    pub restored: Vec<(String, PathBuf)>,
    /// What already existed and was kept: its path, and the name the restored copy got beside it.
    pub kept_beside: Vec<(String, String)>,
    pub files: usize,
    pub bytes: u64,
    /// Files that are damaged or missing in the backup. They were left out.
    pub damaged: Vec<String>,
    pub problems: Vec<String>,
}

enum Copied {
    Good,
    /// Not what the manifest says the backup holds: nothing was written.
    Damaged,
}

/// A name in `parent` that nothing has, not even a broken link: `name`, or
/// `name (restored <date>)` with a number when that is taken too. The flag
/// says that `name` itself was taken.
fn free_name(parent: &Path, name: &str, today: &str) -> Result<(String, bool), Error> {
    let free = |candidate: &str| {
        let path = parent.join(candidate);
        kind_of(&path).map(|kind| matches!(kind, Kind::Missing)).map_err(io_at(&path))
    };
    if free(name)? {
        return Ok((name.to_owned(), false));
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    let mut n = 1;
    loop {
        let candidate =
            if n == 1 { format!("{stem} (restored {today}){extension}") } else { format!("{stem} (restored {today} {n}){extension}") };
        if free(&candidate)? {
            return Ok((candidate, true));
        }
        n += 1;
    }
}

struct Restorer<'a> {
    current: PathBuf,
    dest: &'a Path,
    today: String,
    progress: &'a Progress,
    buffer: Vec<u8>,
    report: RestoreReport,
}

/// Restore from the backup in `backup`. An error means the destination was
/// refused, the disk written to failed, or the user stopped it; a project
/// that was being built then is removed again, and what was finished stays.
pub fn restore(backup: &Path, selection: &Selection, destination: &Destination, progress: &Progress) -> Result<RestoreReport, Error> {
    let opened = open(backup, Use::Existing)?;
    let dest = match destination {
        Destination::NewFolder(dir) | Destination::Library(dir) => dir.as_path(),
    };
    if fsio::is_inside(backup, dest) || fsio::is_inside(dest, backup) {
        return Err(refused("Choose a folder outside the backup folder to restore into."));
    }
    match destination {
        Destination::NewFolder(dir) => match fs::metadata(dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir_all(dir).map_err(io_at(dir))?,
            Err(e) => return Err(io_at(dir)(e)),
            Ok(meta) if meta.is_dir() && fs::read_dir(dir).map_err(io_at(dir))?.next().is_none() => {}
            Ok(_) => {
                return Err(refused(format!(
                    "“{}” already holds files. Choose a new or empty folder. Nothing there was changed.",
                    dir.display()
                )));
            }
        },
        Destination::Library(dir) => {
            if !fs::metadata(dir).is_ok_and(|meta| meta.is_dir()) {
                return Err(refused(format!("The projects folder “{}” was not found. Nothing was restored.", dir.display())));
            }
        }
    }
    let mut projects: BTreeMap<&str, Vec<(&String, &FileRecord)>> = BTreeMap::new();
    let mut loose = Vec::new();
    for (path, record) in &opened.manifest.files {
        match project_of(path) {
            Some(project) => projects.entry(project).or_default().push((path, record)),
            None => loose.push((path, record)),
        }
    }
    let mut restorer = Restorer {
        current: opened.root.join(CURRENT),
        dest,
        today: fsio::now_utc()[..10].to_owned(),
        progress,
        buffer: vec![0u8; 1 << 20],
        report: RestoreReport { into: dest.to_path_buf(), ..Default::default() },
    };
    let chosen: Vec<&str> = match selection {
        Selection::Everything => projects.keys().copied().collect(),
        Selection::Projects(names) => {
            loose.clear();
            let mut chosen = Vec::new();
            for name in names {
                match projects.get_key_value(name.as_str()) {
                    Some((project, _)) => chosen.push(*project),
                    None => restorer.report.problems.push(format!("{name} is not in this backup.")),
                }
            }
            chosen
        }
    };
    progress.set_total(chosen.iter().map(|p| projects[p].len()).sum::<usize>() + loose.len());
    let not_whole = |name: &str| {
        format!(
            "The backup's copy of {name} is not whole: the last backup of it was interrupted, or a check found files damaged or missing. What was restored may mix old and new files. Back up again before you rely on this backup."
        )
    };
    for project in chosen {
        progress.stop_if_cancelled()?;
        if opened.manifest.unsettled.contains(project) {
            restorer.report.problems.push(not_whole(project));
        }
        restorer.project(project, &projects[project])?;
    }
    for (path, record) in loose {
        progress.stop_if_cancelled()?;
        restorer.loose_file(path, record)?;
    }
    Ok(restorer.report)
}

impl Restorer<'_> {
    /// The real folder a restored `rel` goes into, and its own name. `None`,
    /// with the reason written down, when it cannot be placed.
    fn place(&mut self, rel: &str) -> Result<Option<(PathBuf, String)>, Error> {
        if !safe_rel(rel) {
            self.report.problems.push(format!("“{rel}” is not a path a backup may hold. It was not restored."));
            return Ok(None);
        }
        let name = rel.rsplit('/').next().unwrap_or(rel).to_owned();
        match real_dirs(self.dest, parent_rel(rel)) {
            Ok(parent) => Ok(Some((parent, name))),
            Err(Error::Refused(why)) => {
                self.report.problems.push(format!("{rel} was not restored: {why}"));
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    fn project(&mut self, project: &str, files: &[(&String, &FileRecord)]) -> Result<(), Error> {
        self.progress.working_on(project);
        let Some((parent, name)) = self.place(project)? else { return Ok(()) };
        // Built under a name of its own, so that no half project ever has a project's name.
        let stage = parent.join(format!(".{name}.restoring-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir(&stage).map_err(io_at(&stage))?;
        let mut read_only = Vec::new();
        for (path, record) in files {
            let inner = &path[project.len() + 1..];
            match self.copy_verified(path, record, &stage, inner) {
                Ok(Copied::Good) if record.read_only => read_only.push(inner),
                Ok(Copied::Good) => {}
                Ok(Copied::Damaged) => self.report.damaged.push((*path).clone()),
                Err(e) => {
                    // Made by this call a moment ago, under a name of its own.
                    let _ = fs::remove_dir_all(&stage);
                    return Err(e);
                }
            }
        }
        let (final_name, taken) = free_name(&parent, &name, &self.today)?;
        let target = parent.join(&final_name);
        // The name was free a moment ago. Should something have taken it since, a folder is not replaced by this.
        if let Err(e) = fs::rename(&stage, &target) {
            let staged = stage.file_name().unwrap_or_default().to_string_lossy();
            self.report
                .problems
                .push(format!("{project} was restored as “{staged}” and could not be given its name ({e}). Rename it by hand."));
            return Ok(());
        }
        for inner in read_only {
            mark_read_only(&join_rel(&target, inner));
        }
        if taken {
            self.report.kept_beside.push((project.to_owned(), final_name));
        }
        self.report.restored.push((project.to_owned(), target));
        Ok(())
    }

    fn loose_file(&mut self, path: &str, record: &FileRecord) -> Result<(), Error> {
        self.progress.working_on(path);
        let Some((parent, name)) = self.place(path)? else { return Ok(()) };
        let (final_name, taken) = free_name(&parent, &name, &self.today)?;
        match self.copy_verified(path, record, &parent, &final_name) {
            Ok(Copied::Good) => {
                if record.read_only {
                    mark_read_only(&parent.join(&final_name));
                }
                if taken {
                    self.report.kept_beside.push((path.to_owned(), final_name));
                }
            }
            Ok(Copied::Damaged) => self.report.damaged.push(path.to_owned()),
            // Taken in this instant: what is there stays.
            Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::AlreadyExists => {
                self.report.problems.push(format!("{path} was not restored: a file of that name appeared while it was copied."));
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }

    /// Copy the backup's `rel` to `dir/inner`, which must not exist, and keep
    /// the copy only when its bytes are what the manifest says.
    fn copy_verified(&mut self, rel: &str, record: &FileRecord, dir: &Path, inner: &str) -> Result<Copied, Error> {
        self.progress.file_done();
        let source = match plain_file(&self.current, rel) {
            Ok(Some((path, meta))) if meta.len() == record.size => path,
            _ => return Ok(Copied::Damaged),
        };
        let Ok(mut input) = File::open(&source) else { return Ok(Copied::Damaged) };
        real_dirs(dir, parent_rel(inner))?;
        let place = join_rel(dir, inner);
        let mut output = fs::OpenOptions::new().write(true).create_new(true).open(&place).map_err(io_at(&place))?;
        let result = match copy_hashed(&mut input, &mut output, &mut self.buffer, self.progress) {
            Err(CopyStop::Cancelled) => Err(Error::Cancelled),
            Err(CopyStop::Write(e)) => Err(io_at(&place)(e)),
            Err(CopyStop::Read(_)) => Ok(Copied::Damaged),
            Ok((_, sha256)) if sha256 != record.sha256 => Ok(Copied::Damaged),
            Ok((len, _)) => {
                if let Some(time) = record.modified.and_then(time_of) {
                    let _ = output.set_modified(time);
                }
                self.report.files += 1;
                self.report.bytes += len;
                output.sync_all().map(|()| Copied::Good).map_err(io_at(&place))
            }
        };
        drop(output);
        if !matches!(result, Ok(Copied::Good)) {
            // The file this call made a moment ago: never one that was there.
            let _ = fs::remove_file(&place);
        }
        result
    }
}

fn mark_read_only(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        let mut permissions = meta.permissions();
        permissions.set_readonly(true);
        let _ = fs::set_permissions(path, permissions);
    }
}
