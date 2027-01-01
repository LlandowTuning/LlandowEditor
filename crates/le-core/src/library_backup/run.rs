//! One backup run: list the library, copy what changed, move what was replaced
//! or deleted to this run's history folder, then clear old history.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use super::*;
use crate::project::CACHE_DIR;
use crate::project::fsio::is_temp_name;

pub struct RunOptions<'a> {
    /// The projects folder.
    pub library: &'a Path,
    pub backup: &'a Path,
    /// The id of the backup this folder held at the last run, `None` the first
    /// time and when the user has just chosen the folder. With an id, a folder
    /// that is missing or holds another backup is refused, so a run never
    /// starts a new backup on whatever disk has the letter today.
    pub expect_id: Option<&'a str>,
    /// How many days a replaced or deleted file stays in history (at least
    /// one). `None` keeps everything.
    pub keep_days: Option<u32>,
    /// The user has said yes to a run that takes much of the backup for
    /// deleted: one for another projects folder than the backup was made
    /// from, or one that finds more than half of its files gone. Without it
    /// such a run is answered with [`Error::Ask`] and changes nothing.
    pub allow_big_loss: bool,
}

/// What a run did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunReport {
    pub backup_id: String,
    pub started_at: String,
    pub finished_at: String,
    /// What the backup holds now.
    pub projects: usize,
    pub files: usize,
    pub bytes: u64,
    pub copied_files: usize,
    pub copied_bytes: u64,
    /// Files moved to this run's history folder.
    pub to_history: usize,
    pub cleared: PruneReport,
    /// What should have been copied and was not, by name.
    pub problems: Vec<String>,
    /// Links in the library: never followed, so not copied.
    pub skipped: Vec<String>,
    pub notes: Vec<String>,
    /// Stopped by the user. What was copied until then is kept.
    pub cancelled: bool,
    /// Every file this run copied read back from the backup as it was written.
    pub checked: bool,
}

impl RunReport {
    /// Nothing was left out.
    pub fn good(&self) -> bool {
        !self.cancelled && self.problems.is_empty()
    }
}

/// A file of the library as it was when its folder was listed.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Seen {
    rel: String,
    size: u64,
    modified: Option<Stamp>,
    read_only: bool,
}

fn seen(rel: String, meta: &fs::Metadata) -> Seen {
    Seen { rel, size: meta.len(), modified: stamp_of(meta), read_only: meta.permissions().readonly() }
}

/// What is copied as one: a project folder, or a file outside every project.
struct Unit {
    name: String,
    project: bool,
    /// Sorted by path.
    files: Vec<Seen>,
    /// Why it cannot be copied whole as listed.
    trouble: Option<String>,
}

#[cfg(test)]
thread_local! {
    /// Run once, just after the projects folder itself was listed: a test
    /// takes folders away here, as a disk that drops out would.
    pub(super) static AFTER_ROOT_LISTING: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

#[derive(Default)]
struct Walk {
    units: Vec<Unit>,
    skipped: Vec<String>,
    problems: Vec<String>,
    /// Folders that could not be listed, and links: what the backup holds
    /// under them is not taken as deleted.
    unknown: Vec<String>,
}

/// The names in `dir`, sorted, and how many could not be read as text.
fn sorted_names(dir: &Path) -> io::Result<(Vec<String>, usize)> {
    let (mut names, mut odd) = (Vec::new(), 0);
    for entry in fs::read_dir(dir)? {
        match entry?.file_name().into_string() {
            Ok(name) => names.push(name),
            Err(_) => odd += 1,
        }
    }
    names.sort();
    Ok((names, odd))
}

/// A project that a restore was still building when it was cut off
/// (`.name.restoring-<id>`): never whole, so never backed up.
fn is_restoring_name(name: &str) -> bool {
    name.starts_with('.')
        && name.rsplit_once(".restoring-").is_some_and(|(_, id)| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Whether `path` is one of `unknown` or lies under one.
fn covers(unknown: &[String], path: &str) -> bool {
    unknown.iter().any(|u| path.strip_prefix(u.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
}

/// The tool's own unfinished copies from a run that was cut off. The caller
/// holds the backup's lock, so no run is using them.
fn clear_incoming(incoming: &Path) {
    let Ok((names, _)) = sorted_names(incoming) else { return };
    for name in names {
        let ours = name.strip_suffix(".part").is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
        let path = incoming.join(&name);
        if ours && matches!(kind_of(&path), Ok(Kind::File(_))) {
            let _ = fs::remove_file(&path);
        }
    }
}

fn child_of(rel: &str, name: &str) -> String {
    if rel.is_empty() { name.to_owned() } else { format!("{rel}/{name}") }
}

impl Walk {
    fn folder(&mut self, dir: &Path, rel: &str, depth: usize, progress: &Progress) -> Result<(), Error> {
        progress.stop_if_cancelled()?;
        let (names, odd) = match sorted_names(dir) {
            Ok(names) => names,
            // The library itself must be readable; a folder inside it is named and left out.
            Err(e) if rel.is_empty() => return Err(io_at(dir)(e)),
            Err(e) => {
                self.unknown.push(rel.to_owned());
                listed(&mut self.problems, format!("The folder {rel} could not be read and was not backed up: {e}"));
                return Ok(());
            }
        };
        #[cfg(test)]
        if rel.is_empty()
            && let Some(hook) = AFTER_ROOT_LISTING.with(|hook| hook.borrow_mut().take())
        {
            hook();
        }
        if odd > 0 {
            let place = if rel.is_empty() { "the projects folder" } else { rel };
            listed(&mut self.problems, format!("{odd} names in {place} cannot be read as text. Those were not backed up."));
        }
        for name in names {
            if is_temp_name(&name) || is_restoring_name(&name) {
                continue;
            }
            let path = dir.join(&name);
            let child = child_of(rel, &name);
            match kind_of(&path) {
                Err(e) => {
                    listed(&mut self.problems, format!("{child} could not be read and was not backed up: {e}"));
                    self.unknown.push(child);
                }
                Ok(Kind::Link) => {
                    listed(&mut self.skipped, format!("{child} is a link. It was not followed."));
                    self.unknown.push(child);
                }
                // An editor cache outside a project (in a deleted one): made again when needed.
                Ok(Kind::Dir) if name == CACHE_DIR => {}
                Ok(Kind::Dir) if is_project_name(&name) => {
                    progress.working_on(&child);
                    let unit = list_project(&path, &child, &mut self.skipped, &mut self.unknown);
                    self.units.push(unit);
                }
                Ok(Kind::Dir) if depth >= MAX_DEPTH => {
                    listed(&mut self.problems, format!("{child} is nested too deep and was not backed up."));
                    self.unknown.push(child);
                }
                Ok(Kind::Dir) => self.folder(&path, &child, depth + 1, progress)?,
                Ok(Kind::File(meta)) => {
                    self.units.push(Unit { name: child.clone(), project: false, files: vec![seen(child, &meta)], trouble: None });
                }
                // Listed a moment ago and not there now: deleted in this instant, or the
                // disk is going away. It is not taken as deleted; the next run sees which.
                Ok(Kind::Missing) => {
                    listed(
                        &mut self.problems,
                        format!(
                            "{child} was listed in the projects folder and then could not be found. Its copy in the backup was left as it is."
                        ),
                    );
                    self.unknown.push(child);
                }
                Ok(Kind::Other) => {}
            }
        }
        Ok(())
    }
}

/// Every file of the project folder `dir`, leaving out its cache folder (the
/// editor makes it again) and leftover temporary files (never whole).
fn list_project(dir: &Path, name: &str, skipped: &mut Vec<String>, unknown: &mut Vec<String>) -> Unit {
    let mut unit = Unit { name: name.to_owned(), project: true, files: Vec::new(), trouble: None };
    list_into(dir, name, 0, &mut unit, skipped, unknown);
    unit.files.sort_by(|a, b| a.rel.cmp(&b.rel));
    unit
}

fn list_into(dir: &Path, rel: &str, depth: usize, unit: &mut Unit, skipped: &mut Vec<String>, unknown: &mut Vec<String>) {
    let (names, odd) = match sorted_names(dir) {
        Ok(names) => names,
        Err(e) => {
            unknown.push(rel.to_owned());
            unit.trouble.get_or_insert(format!("its folder {rel} could not be read ({e})"));
            return;
        }
    };
    if odd > 0 {
        unit.trouble.get_or_insert(format!("a name in {rel} cannot be read as text"));
    }
    for name in names {
        if is_temp_name(&name) || (depth == 0 && name == CACHE_DIR) {
            continue;
        }
        let path = dir.join(&name);
        let child = child_of(rel, &name);
        match kind_of(&path) {
            Err(e) => {
                unit.trouble.get_or_insert(format!("{child} could not be read ({e})"));
                unknown.push(child);
            }
            Ok(Kind::Link) => {
                listed(skipped, format!("{child} is a link. It was not followed."));
                unknown.push(child);
            }
            Ok(Kind::Dir) if depth >= MAX_DEPTH => {
                unit.trouble.get_or_insert(format!("{child} is nested too deep"));
                unknown.push(child);
            }
            Ok(Kind::Dir) => list_into(&path, &child, depth + 1, unit, skipped, unknown),
            Ok(Kind::File(meta)) => unit.files.push(seen(child, &meta)),
            // Listed and then not there: not taken as deleted in this run.
            Ok(Kind::Missing) => {
                unit.trouble.get_or_insert(format!("{child} was listed and then could not be found"));
                unknown.push(child);
            }
            Ok(Kind::Other) => {}
        }
    }
}

/// A file copied to `incoming/`, whole and hashed, waiting to be put in place.
struct Staged {
    seen: Seen,
    temp: PathBuf,
    sha256: String,
}

fn remove_temps(temps: &[PathBuf]) {
    for temp in temps {
        // Files this run made a moment ago, and not yet anything's copy.
        let _ = fs::remove_file(temp);
    }
}

/// What stands in the backup where a copied file goes.
enum Old {
    Nothing,
    /// The same bytes: it stays, and the new copy is dropped.
    Same,
    /// Moved to history first.
    Replace,
}

enum Outcome {
    Done,
    /// Not copied, for a reason that may pass: tried again at the end.
    Later(String),
}

struct Runner<'a> {
    library: &'a Path,
    opened: Opened,
    progress: &'a Progress,
    report: RunReport,
    unknown: Vec<String>,
    /// Every path the library holds, in lower case, where names that differ
    /// only by case are one file (Windows, macOS). A folder renamed from
    /// `golf` to `Golf` is then still the same copy, not a deleted one.
    same_but_case: BTreeSet<String>,
    /// This run's folder under `history/`, made when the first file moves there.
    history_dir: Option<PathBuf>,
    run_name: String,
    saved: Instant,
    /// Folders in `current/` a file was moved out of. Those left empty are removed.
    emptied: BTreeSet<String>,
    buffer: Vec<u8>,
}

/// Back up the library. An error means that nothing was changed, or that the
/// backup disk failed part-way; what was finished until then is in the
/// manifest either way, and the next run goes on from there.
pub fn run(options: &RunOptions<'_>, progress: &Progress) -> Result<RunReport, Error> {
    let now = now_secs();
    if !fs::metadata(options.library).is_ok_and(|meta| meta.is_dir()) {
        return Err(refused(format!("The projects folder “{}” was not found. Nothing was backed up.", options.library.display())));
    }
    check_places(options.library, options.backup)?;
    let mut opened = open(options.backup, Use::Run { expect: options.expect_id })?;
    // A backup follows one projects folder. Pointed at another, a run would take
    // every project of the first for deleted and move it to history.
    let made_from = Path::new(&opened.manifest.library);
    let same_folder = fsio::is_inside(made_from, options.library) && fsio::is_inside(options.library, made_from);
    if !options.allow_big_loss && !opened.manifest.library.is_empty() && !opened.manifest.files.is_empty() && !same_folder {
        return Err(Error::Ask(format!(
            "This backup was made from “{}”, and the projects folder is now “{}”. A backup would move every project that is not in the projects folder now to the backup's history. Nothing was changed. To get those projects back, restore from the backup first.",
            made_from.display(),
            options.library.display()
        )));
    }
    progress.working_on("Reading the projects folder");
    let mut walk = Walk::default();
    walk.folder(options.library, "", 0, progress)?;
    let source_files: usize = walk.units.iter().map(|unit| unit.files.len()).sum();
    if source_files == 0 && !opened.manifest.files.is_empty() {
        return Err(refused(format!(
            "The projects folder holds no files now, but the backup holds {}. Nothing was changed, in case the projects folder is on a disk that is not connected.",
            opened.manifest.files.len()
        )));
    }
    if !options.allow_big_loss {
        let files = || walk.units.iter().flat_map(|unit| &unit.files);
        let present: BTreeSet<&str> = files().map(|file| file.rel.as_str()).collect();
        let any_case: BTreeSet<String> =
            if cfg!(any(windows, target_os = "macos")) { files().map(|file| file.rel.to_lowercase()).collect() } else { BTreeSet::new() };
        let held = opened.manifest.files.len();
        let lost = opened
            .manifest
            .files
            .keys()
            .filter(|path| !present.contains(path.as_str()) && !any_case.contains(&path.to_lowercase()) && !covers(&walk.unknown, path))
            .count();
        // So many gone at once is more often a wrong or half-connected folder than a clear-out.
        if lost * 2 > held {
            return Err(Error::Ask(format!(
                "{lost} of the {held} files in the backup are no longer in the projects folder. A backup would move them to the backup's history. Nothing was changed, in case projects are missing by mistake."
            )));
        }
    }
    progress.set_total(source_files);
    for name in [CURRENT, INCOMING] {
        real_dirs(&opened.root, name)?;
    }
    clear_incoming(&opened.root.join(INCOMING));
    let started_at = fsio::format_utc(now);
    let report = RunReport {
        backup_id: opened.manifest.backup_id.clone(),
        started_at: started_at.clone(),
        notes: std::mem::take(&mut opened.notes),
        checked: true,
        ..RunReport::default()
    };
    let mut runner = Runner {
        library: options.library,
        opened,
        progress,
        report,
        unknown: Vec::new(),
        same_but_case: BTreeSet::new(),
        history_dir: None,
        // No colons: Windows does not allow them in a name.
        run_name: started_at.replace(':', ""),
        saved: Instant::now(),
        emptied: BTreeSet::new(),
        buffer: vec![0u8; 1 << 20],
    };
    match runner.all(walk) {
        Ok(()) => {}
        Err(Error::Cancelled) => runner.report.cancelled = true,
        Err(e) => {
            // The backup disk failed. Keep the list true to what was finished.
            let _ = runner.opened.save();
            return Err(e);
        }
    }
    runner.finish(options.keep_days, now)
}

impl Runner<'_> {
    fn all(&mut self, walk: Walk) -> Result<(), Error> {
        let Walk { units, skipped, problems, unknown } = walk;
        self.report.skipped = skipped;
        self.report.problems = problems;
        self.unknown = unknown;
        if cfg!(any(windows, target_os = "macos")) {
            self.same_but_case = units.iter().flat_map(|unit| &unit.files).map(|file| file.rel.to_lowercase()).collect();
        }
        let mut later = Vec::new();
        for (index, unit) in units.iter().enumerate() {
            self.progress.stop_if_cancelled()?;
            if let Outcome::Later(why) = self.unit(unit)? {
                later.push((index, why));
            }
            if self.saved.elapsed() > Duration::from_secs(30) {
                self.save()?;
            }
        }
        // Tried again at the end: a project that was being saved is usually quiet by now.
        for wait in [1, 3] {
            if later.is_empty() {
                break;
            }
            self.pause(Duration::from_secs(wait))?;
            let mut still = Vec::new();
            for (index, _) in later {
                // Gone since it was listed: said, and not taken as deleted in this run.
                let Some(fresh) = self.relist(&units[index]) else {
                    still.push((index, "it could no longer be found in the projects folder".to_owned()));
                    continue;
                };
                if let Outcome::Later(why) = self.unit(&fresh)? {
                    still.push((index, why));
                }
            }
            later = still;
        }
        for (index, why) in later {
            let name = &units[index].name;
            let prefix = format!("{name}/");
            let held = self.opened.manifest.files.contains_key(name)
                || self.opened.manifest.files.range(prefix.clone()..).next().is_some_and(|(path, _)| path.starts_with(&prefix));
            let kept = if self.opened.manifest.unsettled.contains(name) {
                "Some of its files in the backup had already been replaced, so the backup's copy mixes old and new files until the next backup finishes it."
            } else if held {
                "The backup keeps its previous copy."
            } else {
                "The backup has no copy of it yet."
            };
            listed(&mut self.report.problems, format!("{name} was not backed up: {why}. {kept}"));
        }
        self.remove_gone(&units)?;
        self.remove_emptied();
        Ok(())
    }

    fn save(&mut self) -> Result<(), Error> {
        self.saved = Instant::now();
        self.opened.save()
    }

    fn pause(&self, time: Duration) -> Result<(), Error> {
        let until = Instant::now() + time;
        while Instant::now() < until {
            self.progress.stop_if_cancelled()?;
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }

    /// The unit as the library has it now. `None` when it is gone.
    fn relist(&self, unit: &Unit) -> Option<Unit> {
        let path = join_rel(self.library, &unit.name);
        match kind_of(&path) {
            Ok(Kind::Missing) => None,
            Ok(Kind::Dir) if unit.project => Some(list_project(&path, &unit.name, &mut Vec::new(), &mut Vec::new())),
            Ok(Kind::File(meta)) if !unit.project => {
                Some(Unit { name: unit.name.clone(), project: false, files: vec![seen(unit.name.clone(), &meta)], trouble: None })
            }
            _ => Some(Unit {
                name: unit.name.clone(),
                project: unit.project,
                files: Vec::new(),
                trouble: Some("it could not be read".into()),
            }),
        }
    }

    fn unknown_covers(&self, path: &str) -> bool {
        covers(&self.unknown, path)
    }

    /// The projects folder itself can be listed and holds something: only
    /// then does a name that is not in it mean anything.
    fn library_lists(&self) -> bool {
        fs::read_dir(self.library).is_ok_and(|mut entries| entries.next().is_some_and(|entry| entry.is_ok()))
    }

    fn current(&self) -> PathBuf {
        self.opened.root.join(CURRENT)
    }

    /// Copy one project, or one file outside every project.
    fn unit(&mut self, unit: &Unit) -> Result<Outcome, Error> {
        self.progress.working_on(&unit.name);
        if let Some(trouble) = &unit.trouble {
            return Ok(Outcome::Later(trouble.clone()));
        }
        let current = self.current();
        // A project whose files were being put in place when the list was last
        // written is compared by its bytes, not by what the list says.
        let settled = !self.opened.manifest.unsettled.contains(&unit.name);
        let mut staged = Vec::new();
        let mut temps = Vec::new();
        for file in &unit.files {
            let record = self.opened.manifest.files.get(&file.rel);
            let unchanged = settled
                && record.is_some_and(|r| r.size == file.size && r.modified.is_some() && r.modified == file.modified)
                && matches!(plain_file(&current, &file.rel), Ok(Some((_, meta))) if meta.len() == file.size);
            self.progress.file_done();
            if unchanged {
                continue;
            }
            match self.stage(file) {
                Ok(Ok(copy)) => {
                    temps.push(copy.temp.clone());
                    staged.push(copy);
                }
                Ok(Err(trouble)) => {
                    remove_temps(&temps);
                    return Ok(Outcome::Later(trouble));
                }
                Err(e) => {
                    remove_temps(&temps);
                    return Err(e);
                }
            }
        }
        // What the backup holds of this project that the library no longer has.
        let (mut gone, mut renamed) = (Vec::new(), Vec::new());
        if unit.project {
            let prefix = format!("{}/", unit.name);
            for (path, _) in self.opened.manifest.files.range(prefix.clone()..).take_while(|(path, _)| path.starts_with(&prefix)) {
                if unit.files.binary_search_by(|f| f.rel.as_str().cmp(path)).is_err() && !self.unknown_covers(path) {
                    if self.same_but_case.contains(&path.to_lowercase()) { &mut renamed } else { &mut gone }.push(path.clone());
                }
            }
        }
        // Listed again under the name it has now; the copy itself stays where it is.
        for path in renamed {
            self.opened.manifest.files.remove(&path);
        }
        if staged.is_empty() && gone.is_empty() {
            self.opened.manifest.unsettled.remove(&unit.name);
            return Ok(Outcome::Done);
        }
        // A project is copied as it stood at one moment: nothing in it may have
        // changed between the listing and now.
        if unit.project {
            let again = list_project(&join_rel(self.library, &unit.name), &unit.name, &mut Vec::new(), &mut Vec::new());
            if again.trouble.is_some() || again.files != unit.files {
                remove_temps(&temps);
                return Ok(Outcome::Later("it was being changed while it was copied".into()));
            }
        }
        let outcome = self.publish(unit, settled, staged, gone);
        // Whatever was not moved into place is not left behind.
        remove_temps(&temps);
        outcome
    }

    /// Copy a file of the library into `incoming/`, hashing it on the way. The
    /// inner error is trouble with the file itself: it may pass.
    fn stage(&mut self, file: &Seen) -> Result<Result<Staged, String>, Error> {
        let source = join_rel(self.library, &file.rel);
        let as_listed = |meta: &fs::Metadata| meta.is_file() && meta.len() == file.size && stamp_of(meta) == file.modified;
        let changed = || format!("{} was being changed while it was copied", file.rel);
        let mut input = match File::open(&source) {
            Ok(input) => input,
            Err(e) => return Ok(Err(format!("{} could not be opened ({e})", file.rel))),
        };
        match input.metadata() {
            Ok(meta) if as_listed(&meta) => {}
            Ok(_) => return Ok(Err(changed())),
            Err(e) => return Ok(Err(format!("{} could not be read ({e})", file.rel))),
        }
        let temp = self.opened.root.join(INCOMING).join(format!("{}.part", uuid::Uuid::new_v4().simple()));
        let mut output = fs::OpenOptions::new().write(true).create_new(true).open(&temp).map_err(io_at(&temp))?;
        let copied = copy_hashed(&mut input, &mut output, &mut self.buffer, self.progress);
        let result = match copied {
            Err(CopyStop::Cancelled) => Err(Error::Cancelled),
            Err(CopyStop::Read(e)) => Ok(Err(format!("{} could not be read ({e})", file.rel))),
            Err(CopyStop::Write(e)) => Err(io_at(&temp)(e)),
            // Read to the end, and still as it was listed: the copy is the file as it stood then.
            Ok((len, _)) if len != file.size || !fs::symlink_metadata(&source).is_ok_and(|meta| as_listed(&meta)) => Ok(Err(changed())),
            Ok((_, sha256)) => {
                if let Some(time) = file.modified.and_then(time_of) {
                    let _ = output.set_modified(time);
                }
                // On the disk before it is given a name in the backup.
                output.sync_all().map(|()| Ok(Staged { seen: file.clone(), temp: temp.clone(), sha256 })).map_err(io_at(&temp))
            }
        };
        drop(output);
        if !matches!(result, Ok(Ok(_))) {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    /// Put a unit's copied files in place, moving what they replace, and what
    /// the library no longer has, to history. Nothing is overwritten.
    fn publish(&mut self, unit: &Unit, settled: bool, staged: Vec<Staged>, gone: Vec<String>) -> Result<Outcome, Error> {
        let current = self.current();
        let known = |manifest: &Manifest, rel: &str, size: u64| {
            manifest.files.get(rel).filter(|r| settled && r.size == size).map(|r| r.sha256.clone())
        };
        let mut plan = Vec::with_capacity(staged.len());
        let mut moves = Vec::new();
        for copy in staged {
            let rel = &copy.seen.rel;
            let old = match plain_file(&current, rel) {
                Err(why) => return Ok(Outcome::Later(why)),
                Ok(None) => Old::Nothing,
                Ok(Some((path, meta))) => {
                    // Of the same length, only the bytes say whether it is the same file.
                    let read = match File::open(&path) {
                        Ok(file) if meta.len() == copy.seen.size => hash_file(file, &mut self.buffer, self.progress),
                        _ => Err(HashStop::Unreadable),
                    };
                    match read {
                        Ok((_, sha256)) if sha256 == copy.sha256 => Old::Same,
                        Err(HashStop::Cancelled) => return Err(Error::Cancelled),
                        Ok((size, sha256)) => {
                            moves.push(HistoryFile { path: rel.clone(), size, sha256: Some(sha256), was: Was::Changed });
                            Old::Replace
                        }
                        Err(HashStop::Unreadable) => {
                            let sha256 = known(&self.opened.manifest, rel, meta.len());
                            moves.push(HistoryFile { path: rel.clone(), size: meta.len(), sha256, was: Was::Changed });
                            Old::Replace
                        }
                    }
                }
            };
            plan.push((copy, old));
        }
        for rel in &gone {
            match plain_file(&current, rel) {
                Err(why) => return Ok(Outcome::Later(why)),
                // Already gone from the backup: only its record goes.
                Ok(None) => {}
                Ok(Some((_, meta))) => {
                    let sha256 = known(&self.opened.manifest, rel, meta.len());
                    moves.push(HistoryFile { path: rel.clone(), size: meta.len(), sha256, was: Was::Deleted });
                }
            }
        }
        // Written down before anything moves, so that history never holds a
        // file the manifest does not list, however the run ends.
        if !moves.is_empty() {
            self.list_history(Some(&unit.name), &moves)?;
        }
        for moved in &moves {
            if let Err(why) = self.move_to_history(&moved.path)? {
                return Ok(Outcome::Later(why));
            }
        }
        let mut written = Vec::new();
        for (copy, old) in plan {
            let rel = copy.seen.rel.clone();
            if !matches!(old, Old::Same) {
                match real_dirs(&current, parent_rel(&rel)) {
                    Ok(_) => {}
                    Err(Error::Refused(why)) => return Ok(Outcome::Later(why)),
                    Err(e) => return Err(e),
                }
                let place = join_rel(&current, &rel);
                // What stood here was moved out above. Anything else is not replaced.
                if !matches!(kind_of(&place), Ok(Kind::Missing)) {
                    return Ok(Outcome::Later(format!("the backup holds something else where {rel} goes")));
                }
                fs::rename(&copy.temp, &place).map_err(io_at(&place))?;
                self.report.copied_files += 1;
                self.report.copied_bytes += copy.seen.size;
                written.push((rel.clone(), copy.sha256.clone()));
            }
            let record =
                FileRecord { size: copy.seen.size, sha256: copy.sha256, modified: copy.seen.modified, read_only: copy.seen.read_only };
            self.opened.manifest.files.insert(rel, record);
        }
        for rel in gone {
            self.opened.manifest.files.remove(&rel);
        }
        self.opened.manifest.unsettled.remove(&unit.name);
        // Read back what was just written. Not stopped half-way: it is short.
        let quiet = Progress::default();
        for (rel, sha256) in written {
            let read = match plain_file(&current, &rel) {
                Ok(Some((path, _))) => File::open(&path).ok().and_then(|file| hash_file(file, &mut self.buffer, &quiet).ok()),
                _ => None,
            };
            if !read.is_some_and(|(_, got)| got == sha256) {
                self.opened.manifest.files.remove(&rel);
                self.report.checked = false;
                let line = format!("{rel} did not read back from the backup as it was written. The next backup copies it again.");
                listed(&mut self.report.problems, line);
            }
        }
        Ok(Outcome::Done)
    }

    /// Add `moves` to this run's list in the manifest and save it.
    fn list_history(&mut self, unit: Option<&str>, moves: &[HistoryFile]) -> Result<(), Error> {
        if self.history_dir.is_none() {
            let history = real_dirs(&self.opened.root, HISTORY)?;
            // A folder of this run's own, never one that is already there.
            let mut n = 1;
            let (name, dir) = loop {
                let name = if n == 1 { self.run_name.clone() } else { format!("{}-{n}", self.run_name) };
                let dir = history.join(&name);
                match fs::create_dir(&dir) {
                    Ok(()) => break (name, dir),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                    Err(e) => return Err(io_at(&dir)(e)),
                }
            };
            self.opened.manifest.history.push(HistoryRun { run: name, at: self.report.started_at.clone(), files: Vec::new() });
            self.history_dir = Some(dir);
        }
        if let Some(run) = self.opened.manifest.history.last_mut() {
            run.files.extend_from_slice(moves);
        }
        if let Some(unit) = unit {
            self.opened.manifest.unsettled.insert(unit.to_owned());
        }
        self.save()
    }

    /// Move the backup's copy of `rel` to this run's history folder. The inner
    /// error is a reason the file was left where it is.
    fn move_to_history(&mut self, rel: &str) -> Result<Result<(), String>, Error> {
        let Some(dir) = self.history_dir.clone() else { return Ok(Err("this run has no history folder".into())) };
        match real_dirs(&dir, parent_rel(rel)) {
            Ok(_) => {}
            Err(Error::Refused(why)) => return Ok(Err(why)),
            Err(e) => return Err(e),
        }
        let (from, to) = (join_rel(&self.current(), rel), join_rel(&dir, rel));
        if !matches!(kind_of(&to), Ok(Kind::Missing)) {
            return Ok(Err(format!("this run's history folder already holds {rel}")));
        }
        if let Err(e) = fs::rename(&from, &to) {
            return Ok(Err(format!("the backup's copy of {rel} could not be moved to history ({e})")));
        }
        self.report.to_history += 1;
        self.emptied.insert(parent_rel(rel).to_owned());
        Ok(Ok(()))
    }

    /// Projects and loose files the library no longer has: their copies go to history.
    fn remove_gone(&mut self, units: &[Unit]) -> Result<(), Error> {
        let projects: BTreeSet<&str> = units.iter().filter(|u| u.project).map(|u| u.name.as_str()).collect();
        let loose: BTreeSet<&str> = units.iter().filter(|u| !u.project).map(|u| u.name.as_str()).collect();
        let gone: Vec<String> = self
            .opened
            .manifest
            .files
            .keys()
            .filter(|path| match project_of(path) {
                // Seen in the library: what it lost went with its own copy.
                Some(project) if projects.contains(project) => false,
                _ => !loose.contains(path.as_str()) && !self.unknown_covers(path),
            })
            .cloned()
            .collect();
        if gone.is_empty() {
            return Ok(());
        }
        let unreadable = "The projects folder could not be read at the end of the backup, so nothing that is missing from it was taken as deleted. The backup's copies were left as they are.";
        if !self.library_lists() {
            listed(&mut self.report.problems, unreadable.to_owned());
            return Ok(());
        }
        let current = self.current();
        let mut moves = Vec::new();
        let mut forget = Vec::new();
        // Each project or loose file once: whether the projects folder really has no such name.
        let mut surely_gone: BTreeMap<String, bool> = BTreeMap::new();
        for rel in gone {
            self.progress.stop_if_cancelled()?;
            if self.same_but_case.contains(&rel.to_lowercase()) {
                // The same file under a name that differs only by case: its copy stays.
                forget.push(rel);
                continue;
            }
            let top = project_of(&rel).unwrap_or(rel.as_str());
            let is_gone = match surely_gone.get(top) {
                Some(known) => *known,
                None => {
                    let is_gone = matches!(kind_of(&join_rel(self.library, top)), Ok(Kind::Missing));
                    if !is_gone {
                        listed(
                            &mut self.report.problems,
                            format!(
                                "{top} was not read in this backup, but it is not gone from the projects folder either. Its copy in the backup was left as it is."
                            ),
                        );
                    }
                    surely_gone.insert(top.to_owned(), is_gone);
                    is_gone
                }
            };
            if !is_gone {
                continue;
            }
            match plain_file(&current, &rel) {
                Err(why) => listed(
                    &mut self.report.problems,
                    format!("{rel} is gone from the projects folder, but its copy was left where it is: {why}."),
                ),
                Ok(None) => forget.push(rel),
                Ok(Some((_, meta))) => {
                    let sha256 = self.opened.manifest.files.get(&rel).filter(|r| r.size == meta.len()).map(|r| r.sha256.clone());
                    moves.push(HistoryFile { path: rel, size: meta.len(), sha256, was: Was::Deleted });
                }
            }
        }
        // Asked again after the looking: a disk that went away meanwhile makes every name "not there".
        if !moves.is_empty() && !self.library_lists() {
            listed(&mut self.report.problems, unreadable.to_owned());
            moves.clear();
        }
        if !moves.is_empty() {
            self.list_history(None, &moves)?;
        }
        for moved in moves {
            match self.move_to_history(&moved.path)? {
                Ok(()) => forget.push(moved.path),
                Err(why) => listed(&mut self.report.problems, format!("{} is gone from the projects folder, but {why}.", moved.path)),
            }
        }
        for rel in forget {
            self.opened.manifest.files.remove(&rel);
        }
        Ok(())
    }

    /// Remove the folders in `current/` that this run left empty. A folder
    /// with anything in it stays: only an empty one can be removed this way.
    fn remove_emptied(&mut self) {
        let current = self.current();
        for rel in std::mem::take(&mut self.emptied).iter().rev() {
            let mut rel = rel.as_str();
            while !rel.is_empty() {
                let dir = join_rel(&current, rel);
                if !matches!(kind_of(&dir), Ok(Kind::Dir)) || fs::remove_dir(&dir).is_err() {
                    break;
                }
                rel = parent_rel(rel);
            }
        }
    }

    fn finish(mut self, keep_days: Option<u32>, now: i64) -> Result<RunReport, Error> {
        // Old history is cleared only by a run that went through, and only when
        // the clock agrees with the run before: not earlier than it, and not
        // further on than the time to keep. One run with a wrong clock then
        // clears nothing; after a real long gap the run after this one clears.
        if !self.report.cancelled
            && let Some(days) = keep_days
        {
            let previous = self.opened.manifest.last_run.as_ref().and_then(|run| parse_utc(&run.started_at));
            let keep = i64::from(days.max(1)) * DAY;
            if previous.is_some_and(|before| now >= before && now - before <= keep) {
                self.report.cleared = prune::apply(&self.opened.root, &mut self.opened.manifest, days, now);
            } else if previous.is_some() && self.opened.manifest.history.iter().any(|run| !run.files.is_empty()) {
                self.report.notes.push(
                    "Old history was not cleared this time: the backup before this one is longer ago than the time to keep history, or the clock has gone back. The next backup clears it."
                        .to_owned(),
                );
            }
        }
        let manifest = &mut self.opened.manifest;
        self.report.projects = manifest.projects().len();
        self.report.files = manifest.files.len();
        self.report.bytes = manifest.total_bytes();
        self.report.finished_at = fsio::now_utc();
        manifest.library = self.library.display().to_string();
        manifest.last_run = Some(RunRecord {
            started_at: self.report.started_at.clone(),
            finished_at: self.report.finished_at.clone(),
            complete: self.report.good(),
            projects: self.report.projects,
            files: self.report.files,
            bytes: self.report.bytes,
            copied_files: self.report.copied_files,
            problems: self.report.problems.clone(),
        });
        self.save()?;
        Ok(self.report)
    }
}
