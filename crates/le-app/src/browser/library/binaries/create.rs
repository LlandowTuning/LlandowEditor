//! Making the proposed projects: what each one will hold, as the preview
//! showed it, and the job that writes them. The files of the chosen folder are
//! only read, and only if they are still what the preview showed. A project
//! goes into a folder made for it, and is removed again if it cannot be
//! finished.
use super::super::runner::{self, Refusal};
use super::scan::Folder;
use crate::project::file_hints;
use crate::services::converting::{place, remove_empty, reserve, safe_folder};
use eframe::egui;
use le_core::folder_sort::{Group, Proposal, base_name};
use le_core::limits::MAX_ELEMENT_BYTES;
use le_core::project::versions::{ImportDetails, VersionProps, add_import_note, import_record};
use le_core::project::{EXTENSION, Project, fsio};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

pub(super) const TITLE: &str = "Import a folder of binaries";

/// A project is built in a folder whose name starts with this, beside its
/// final place. The project list and the folder scans pass over names that
/// start with a dot, so a project that was never finished is never shown.
const BUILDING: &str = ".importing ";

/// One file of a planned project, as it was when the folder was read.
#[derive(Clone, Debug)]
pub(super) struct Member {
    pub path: PathBuf,
    /// Relative to the chosen folder.
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

/// One project to make.
#[derive(Clone, Debug)]
pub(super) struct Planned {
    /// Folders below the run's own folder, as in the chosen folder.
    pub folders: Vec<String>,
    pub title: String,
    /// `None`: nobody has said which file it is, so the project is skipped.
    pub original: Option<Member>,
    /// Oldest first.
    pub versions: Vec<Member>,
    /// Vehicle and ECU details that the names give.
    pub details: Vec<(&'static str, String)>,
    /// Why the preview expects the project to be skipped.
    pub skip: Option<String>,
}

impl Planned {
    /// The project with its folders, for lists.
    pub(super) fn label(&self) -> String {
        self.folders.iter().map(String::as_str).chain([self.title.as_str()]).collect::<Vec<_>>().join("/")
    }
}

/// What the proposal makes, project by project in its order. `details` fills
/// in what file and folder names say about the vehicle and the ECU.
pub(super) fn plan(folder: &Folder, proposal: &Proposal, details: bool) -> Vec<Planned> {
    let chosen = folder.source.file_name().map(PathBuf::from).unwrap_or_default();
    let member = |file: usize| {
        let (found, source) = (&folder.files[file], &folder.sources[file]);
        Member { path: source.path.clone(), name: found.name.clone(), size: found.size, sha256: source.sha256.clone() }
    };
    let planned = |group: &Group| {
        // Named after the Original; while there is none, after the first file.
        let named = &folder.files[group.original.unwrap_or(group.members[0])];
        let mut at = place(&named.name);
        // `ori.bin` says nothing about the car: the folder it is in does.
        if let Some(parent) = named.folder().rsplit('/').next().filter(|parent| !parent.is_empty() && base_name(named.file()).is_empty()) {
            at.title = safe_folder(parent, "Project");
        }
        let mut versions: Vec<usize> = group.versions().collect();
        versions.sort_by_key(|&file| (folder.files[file].modified.unwrap_or(i64::MAX), &folder.files[file].name));
        Planned {
            folders: at.folders,
            title: at.title,
            original: group.original.map(member),
            versions: versions.into_iter().map(member).collect(),
            // Only names inside the chosen folder count, and its own.
            details: if details { file_hints::from_path(&chosen.join(&named.name)) } else { Vec::new() },
            skip: None,
        }
    };
    proposal.groups.iter().map(planned).collect()
}

/// Why the project cannot be made below `run`: its paths would be longer than
/// Windows programs open. The same test as the WinOLS folder import's.
#[cfg(windows)]
pub(super) fn too_long(run: &Path, item: &Planned) -> Option<String> {
    use crate::services::converting::{PATH_LIMIT, Place};
    let file = item.original.as_ref().or(item.versions.first())?;
    let at = Place { folders: item.folders.clone(), title: item.title.clone() };
    let length = at.longest_path(run, &file.name).saturating_add(BUILDING.len());
    (length > PATH_LIMIT).then(|| format!("Its project path would be {length} characters, and Windows allows {PATH_LIMIT}."))
}

#[cfg(not(windows))]
pub(super) fn too_long(_: &Path, _: &Planned) -> Option<String> {
    None
}

/// The name wanted for the folder that will hold a run's projects.
fn run_name(source: &Path) -> String {
    let chosen = source.file_name().unwrap_or_default().to_string_lossy();
    safe_folder(chosen.trim_start_matches('.'), "Binaries")
}

/// Where a run started now would put its projects. Only looks.
pub(super) fn destination(root: &Path, source: &Path) -> PathBuf {
    let name = run_name(source);
    let numbered = |number: u32| root.join(if number == 1 { name.clone() } else { format!("{name} ({number})") });
    (1..10_000).map(numbered).find(|folder| !folder.exists()).unwrap_or_else(|| numbered(1))
}

/// What a run has made, for the project list to take when the run has ended.
#[derive(Default)]
pub(super) struct Made {
    pub projects: Mutex<Vec<PathBuf>>,
    pub ended: AtomicBool,
}

/// A run that was started.
pub(super) struct Running {
    /// The run's own folder.
    pub run: PathBuf,
    pub made: Arc<Made>,
}

struct Create {
    run: PathBuf,
    made: Arc<Made>,
}

impl runner::Work for Create {
    type Item = Planned;

    fn label(&self, item: &Planned) -> String {
        item.label()
    }

    fn run(&self, item: &Planned, _: Option<&mut Project>) -> Result<String, Refusal> {
        let (folder, what) = create(&self.run, item)?;
        self.made.projects.lock().unwrap_or_else(PoisonError::into_inner).push(folder);
        Ok(what)
    }
}

impl Drop for Create {
    /// The job has ended, was stopped, or was never started.
    fn drop(&mut self) {
        remove_empty(&self.run);
        self.made.ended.store(true, Ordering::Release);
    }
}

/// Make the run's own folder under `root`, named after the chosen one, and
/// start the job. A job that cannot start leaves nothing behind.
pub(super) fn start(ctx: &egui::Context, root: &Path, source: &Path, plan: Vec<Planned>) -> Result<Running, String> {
    if let Some(why) = runner::refusal(ctx) {
        return Err(why);
    }
    let run = reserve(root, &run_name(source))?;
    let made = Arc::new(Made::default());
    runner::start(ctx, TITLE, plan, Create { run: run.clone(), made: made.clone() })?;
    Ok(Running { run, made })
}

/// Make one project in a new folder below `run`: all of it or nothing. It is
/// built under a name the project list does not show and gets its own name
/// only when everything is in it, so that a program that is closed half-way
/// leaves nothing that passes for a project.
pub(super) fn create(run: &Path, item: &Planned) -> Result<(PathBuf, String), Refusal> {
    let Some(original) = &item.original else { return Err(Refusal::Skipped("No Original was chosen.".into())) };
    if let Some(why) = too_long(run, item) {
        return Err(Refusal::Skipped(why));
    }
    let image = read(original)?;
    // The folders below the run that are not there yet: a project that fails takes them away again.
    let mut parent = run.to_path_buf();
    let mut fresh = Vec::new();
    for folder in &item.folders {
        parent.push(folder);
        if !parent.exists() {
            fresh.push(parent.clone());
        }
    }
    let made = (|| {
        fs::create_dir_all(&parent).map_err(|e| format!("Could not make the folder {}: {e}", parent.display()))?;
        let building = reserve_project(&parent, &format!("{BUILDING}{}", item.title))?;
        fill(&building, item, original, image).and_then(|what| Ok((claim(&building, &parent, &item.title)?, what))).map_err(|why| {
            // The folder was made here a moment ago: all that is in it is this attempt's.
            let left = fs::remove_dir_all(&building)
                .err()
                .map(|e| format!(" Could not remove the unfinished project at {} — {e}", building.display()))
                .unwrap_or_default();
            format!("{why}{left}")
        })
    })();
    made.map_err(|why| {
        // Deepest first. Only an empty folder goes: one another project uses by now stays.
        for folder in fresh.iter().rev() {
            let _ = fs::remove_dir(folder);
        }
        Refusal::Failed(why)
    })
}

/// Give a finished project its own name, numbered if the name is taken. A
/// folder that is there is never written into: the next name is tried.
fn claim(built: &Path, parent: &Path, title: &str) -> Result<PathBuf, String> {
    let mut failed = String::new();
    // A scanner may hold a new file for a moment: try again a few times.
    for attempt in 0..5 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
        for number in 1..10_000 {
            let folder = parent.join(if number == 1 { format!("{title}.{EXTENSION}") } else { format!("{title} ({number}).{EXTENSION}") });
            if folder.exists() {
                continue;
            }
            match fs::rename(built, &folder) {
                Ok(()) => return Ok(folder),
                // Taken in this very moment.
                Err(_) if folder.exists() => {}
                Err(e) => {
                    failed = e.to_string();
                    break;
                }
            }
        }
    }
    Err(format!("The finished project could not be given its name {title}: {failed}"))
}

/// Make a new project folder, numbering the name if it is taken. Making the
/// folder is the check, so nothing that exists is ever written into.
fn reserve_project(parent: &Path, title: &str) -> Result<PathBuf, String> {
    for number in 1..10_000 {
        let name = if number == 1 { format!("{title}.{EXTENSION}") } else { format!("{title} ({number}).{EXTENSION}") };
        let folder = parent.join(name);
        match fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("Could not make the project folder {}: {e}", folder.display())),
        }
    }
    Err(format!("There is no free name left for the project {title}."))
}

/// The file, only if it is still what the preview showed.
fn read(file: &Member) -> Result<Vec<u8>, String> {
    let bytes = fsio::read_bounded(&file.path, MAX_ELEMENT_BYTES as u64).map_err(|e| format!("{} could not be read: {e}", file.name))?;
    if bytes.len() as u64 != file.size || fsio::sha256_hex(&bytes) != file.sha256 {
        return Err(format!("{} changed after the folder was read.", file.name));
    }
    Ok(bytes)
}

/// Write the project into its reserved folder and say what it holds. The
/// project is closed again when this returns, so its folder can be removed.
fn fill(folder: &Path, item: &Planned, original: &Member, image: Vec<u8>) -> Result<String, String> {
    let mut properties: BTreeMap<String, String> = item.details.iter().map(|(key, value)| ((*key).to_owned(), value.clone())).collect();
    for (key, value) in import_record(&original.path) {
        properties.insert(key.to_owned(), value);
    }
    add_import_note(&mut properties, &original.path);
    let mut project = Project::create_with(folder, &item.title, image, properties).map_err(|e| e.to_string())?;
    let base = project.versions().original_version_id.clone();
    let mut held = HashSet::from([original.sha256.as_str()]);
    let (mut added, mut copies) = (0, 0);
    for version in &item.versions {
        let bytes = read(version)?;
        // The same bytes under another name are not a version.
        if !held.insert(version.sha256.as_str()) {
            copies += 1;
            continue;
        }
        let name = version.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let source = ImportDetails { path: Some(&version.path), layout: None, dates: None };
        project
            .import_with_details(&base, 0, bytes, VersionProps::named(&name), source)
            .map_err(|e| format!("{} was not added: {e}", version.name))?;
        added += 1;
    }
    let mut what = match added {
        0 => "Created with its Original".to_owned(),
        1 => "Created with 1 version".to_owned(),
        n => format!("Created with {n} versions"),
    };
    match copies {
        0 => {}
        1 => what.push_str(" · 1 identical copy left out"),
        n => what.push_str(&format!(" · {n} identical copies left out")),
    }
    Ok(what)
}
