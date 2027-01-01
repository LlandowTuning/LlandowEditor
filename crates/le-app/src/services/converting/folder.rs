//! What a chosen folder of WinOLS projects holds, and where each project goes.
//! Files are found by their extension and told apart by their SHA-256. Nothing
//! here looks inside one, and nothing is sent.
use le_core::index::{INDEX_SCHEMA, Index, MAX_DEPTH};
use le_core::limits::MAX_OLS_BYTES;
use le_core::project::{EXTENSION, attachments, folder_name};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};

/// The project property that remembers which file a project was made from.
pub(crate) const IMPORT_SHA256: &str = "importSha256";

/// Folders below the run's own folder that the project list still looks in.
const MIRRORED: usize = MAX_DEPTH - 2;

/// The longest path most Windows programs open. Elsewhere there is no such limit.
pub(crate) const PATH_LIMIT: usize = if cfg!(windows) { 259 } else { usize::MAX };

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Skip {
    /// The project that already holds this content.
    Imported(String),
    /// Another file of this folder with the same content, which is sent instead.
    Same(String),
    TooLarge,
    Empty,
    Unreadable(String),
    LongPath(usize),
}

impl Skip {
    pub(crate) fn reason(&self) -> String {
        match self {
            Skip::Imported(project) => format!("already imported as {project}"),
            Skip::Same(file) => format!("same content as {file}"),
            Skip::TooLarge => format!("over {} MiB", MAX_OLS_BYTES >> 20),
            Skip::Empty => "the file is empty".into(),
            Skip::Unreadable(why) => format!("it could not be read: {why}"),
            Skip::LongPath(length) => format!("its project path would be {length} characters, and Windows allows {PATH_LIMIT}"),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Found {
    pub path: PathBuf,
    /// Relative to the chosen folder, with `/` separators.
    pub name: String,
    pub size: u64,
    /// Empty when the file was skipped before it was hashed.
    pub sha256: String,
    pub skip: Option<Skip>,
}

#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub source: PathBuf,
    pub root: PathBuf,
    pub files: Vec<Found>,
    /// Other files by lower-case extension; empty for none.
    pub other: BTreeMap<String, usize>,
    pub unread_folders: usize,
    /// Projects whose source file could not be told.
    pub unchecked: bool,
}

impl Plan {
    pub(crate) fn to_send(&self) -> impl Iterator<Item = &Found> {
        self.files.iter().filter(|f| f.skip.is_none())
    }

    /// The name wanted for the folder that will hold this run's projects.
    pub(crate) fn folder_name(&self) -> String {
        let chosen = self.source.file_name().unwrap_or_default().to_string_lossy();
        safe_folder(chosen.trim_start_matches('.'), "WinOLS")
    }
}

/// How far the folder has been read.
#[derive(Default)]
pub(crate) struct Progress {
    pub found: AtomicUsize,
    pub checked: AtomicUsize,
    pub bytes: AtomicU64,
    pub total: AtomicU64,
}

fn cancelled(stop: &AtomicBool) -> Result<(), String> {
    if stop.load(Ordering::Acquire) { Err(String::new()) } else { Ok(()) }
}

/// Walk `source` as the project list walks the projects folder (no links, no
/// hidden entries), leaving projects alone, and decide what would be sent.
/// An empty error means the walk was stopped.
pub(crate) fn scan(source: &Path, root: &Path, limit: usize, stop: &AtomicBool, progress: &Progress) -> Result<Plan, String> {
    let mut plan = Plan { source: source.into(), root: root.into(), ..Default::default() };
    let mut folders = vec![(source.to_path_buf(), String::new())];
    while let Some((dir, rel)) = folders.pop() {
        cancelled(stop)?;
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if rel.is_empty() => return Err(format!("The folder {} could not be read: {e}", dir.display())),
            Err(_) => {
                plan.unread_folders += 1;
                continue;
            }
        };
        for entry in entries {
            let Ok((entry, kind)) = entry.and_then(|e| e.file_type().map(|kind| (e, kind))) else {
                plan.unread_folders += 1;
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            let child = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            // The entry's own type: a link is neither a folder nor a file here.
            if kind.is_dir() {
                if ext != EXTENSION {
                    folders.push((path, child));
                }
            } else if !kind.is_file() {
                continue;
            } else if ext == "ols" {
                let size = entry.metadata().map(|m| m.len());
                let skip = match &size {
                    Err(e) => Some(Skip::Unreadable(e.to_string())),
                    Ok(0) => Some(Skip::Empty),
                    Ok(n) if *n > MAX_OLS_BYTES => Some(Skip::TooLarge),
                    Ok(_) => None,
                };
                let size = size.unwrap_or(0);
                if skip.is_none() {
                    progress.total.fetch_add(size, Ordering::Relaxed);
                }
                progress.found.fetch_add(1, Ordering::Relaxed);
                plan.files.push(Found { path, name: child, size, sha256: String::new(), skip });
            } else {
                *plan.other.entry(ext).or_default() += 1;
            }
        }
    }
    plan.files.sort_by(|a, b| a.name.cmp(&b.name));
    if plan.files.is_empty() {
        return Ok(plan);
    }
    let (known, unchecked) = imported(root, stop)?;
    plan.unchecked = unchecked;
    let run = root.join(plan.folder_name());
    let mut here: HashMap<String, String> = HashMap::new();
    for file in &mut plan.files {
        cancelled(stop)?;
        if file.skip.is_none() {
            match hash(&file.path, stop, progress) {
                Ok((size, sha256)) => (file.size, file.sha256) = (size, sha256),
                Err(skip) => file.skip = Some(skip),
            }
            cancelled(stop)?;
        }
        progress.checked.fetch_add(1, Ordering::Relaxed);
        if file.skip.is_some() {
            continue;
        }
        let length = place(&file.name).longest_path(&run, &file.name);
        file.skip = if let Some(project) = known.get(&file.sha256) {
            Some(Skip::Imported(project.clone()))
        } else if let Some(first) = here.get(&file.sha256) {
            Some(Skip::Same(first.clone()))
        } else if length > limit {
            Some(Skip::LongPath(length))
        } else {
            here.insert(file.sha256.clone(), file.name.clone());
            None
        };
    }
    Ok(plan)
}

fn hash(path: &Path, stop: &AtomicBool, progress: &Progress) -> Result<(u64, String), Skip> {
    let unreadable = |e: std::io::Error| Skip::Unreadable(e.to_string());
    let mut file = fs::File::open(path).map_err(unreadable)?;
    let mut buffer = vec![0; 1 << 20];
    let mut digest = Sha256::new();
    let mut length = 0u64;
    while !stop.load(Ordering::Acquire) {
        let read = file.read(&mut buffer).map_err(unreadable)?;
        if read == 0 {
            break;
        }
        length += read as u64;
        if length > MAX_OLS_BYTES {
            return Err(Skip::TooLarge);
        }
        digest.update(&buffer[..read]);
        progress.bytes.fetch_add(read as u64, Ordering::Relaxed);
    }
    if length == 0 {
        return Err(Skip::Empty);
    }
    Ok((length, digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect()))
}

/// The content of every file a project under `root` was made from: its own
/// record, or else the source file it keeps. The flag says that some project
/// could not be told.
fn imported(root: &Path, stop: &AtomicBool) -> Result<(HashMap<String, String>, bool), String> {
    let mut index = Index { schema_version: INDEX_SCHEMA, root: root.to_string_lossy().into_owned(), entries: Vec::new() };
    let mut unchecked = index.try_refresh(root).is_err();
    let mut known = HashMap::new();
    for entry in &index.entries {
        cancelled(stop)?;
        let suffix = format!(".{EXTENSION}");
        let project = entry.rel_path.strip_suffix(&suffix).unwrap_or(&entry.rel_path).to_owned();
        let recorded = entry.property(IMPORT_SHA256);
        if !recorded.is_empty() {
            known.entry(recorded.to_owned()).or_insert(project);
            continue;
        }
        let files = attachments::read_attachments(&index.path_of(root, entry));
        unchecked |= files.is_empty() && entry.summary.is_none();
        for file in files {
            if file.kind == attachments::CONVERTED_FILE && file.file_name.to_lowercase().ends_with(".ols") {
                known.entry(file.sha256).or_insert_with(|| project.clone());
            }
        }
    }
    Ok((known, unchecked))
}

pub(crate) fn safe_folder(name: &str, fallback: &str) -> String {
    let name = folder_name(&Default::default(), if name.is_empty() { fallback } else { name });
    // A mirrored folder must never pass for a project.
    if Path::new(&name).extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION)) { name.replace('.', "_") } else { name }
}

/// Where the project of one file goes, below the run's folder.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub folders: Vec<String>,
    pub title: String,
}

/// Mirror the file's subfolders. Folders deeper than the project list looks
/// become part of the project's name, after the file's own name.
pub(crate) fn place(name: &str) -> Place {
    let mut folders: Vec<&str> = name.split('/').collect();
    let file = folders.pop().unwrap_or_default();
    let mut title = Path::new(file).file_stem().unwrap_or_default().to_string_lossy().into_owned();
    for deeper in folders.split_off(folders.len().min(MIRRORED)) {
        title = format!("{title} - {deeper}");
    }
    Place { folders: folders.into_iter().map(|f| safe_folder(f, "folder")).collect(), title: safe_folder(&title, "Project") }
}

impl Place {
    /// The longest path the finished project will hold, in Windows characters.
    pub(crate) fn longest_path(&self, run: &Path, name: &str) -> usize {
        let count = |text: &str| text.encode_utf16().count();
        let file = attachments::safe_file_name(name.rsplit('/').next().unwrap_or(name));
        // `attachments/<32>/<file>` or a saved version, whichever is longer.
        let inside = (45 + count(&file)).max(100);
        let folders: usize = self.folders.iter().map(|f| count(f) + 1).sum();
        // Room for " (99)" on a taken name, for the run's folder and the project.
        count(&run.to_string_lossy()) + 5 + 1 + folders + count(&self.title) + 5 + 1 + EXTENSION.len() + 1 + inside
    }
}

/// Make a new folder under `root`, numbering the name if it is taken.
pub(crate) fn reserve(root: &Path, name: &str) -> Result<PathBuf, String> {
    for number in 1u32.. {
        let folder = root.join(if number == 1 { name.to_owned() } else { format!("{name} ({number})") });
        match fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("Could not make the folder {}: {e}", folder.display())),
        }
    }
    Err("No free folder name.".into())
}

/// Remove the folders of a run that ended up with nothing in them.
pub(crate) fn remove_empty(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) && !path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION)) {
            remove_empty(&path);
        }
    }
    // Fails, as it should, while anything is left inside.
    let _ = fs::remove_dir(folder);
}

#[cfg(test)]
mod tests;
