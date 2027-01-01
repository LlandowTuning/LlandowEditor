//! Reading the chosen folder: which of its files could be binaries, and what
//! the sorting rules need to know of each. Files are only read here. Nothing
//! is written and nothing is sent.
use crate::project::drop_in::{Kind, classify};
use le_core::folder_sort::{self, Candidate, Content, Proposal};
use le_core::formats::FileFormat;
use le_core::limits::MAX_ELEMENT_BYTES;
use le_core::project::{EXTENSION, fsio};
use le_services::online::ContainerKind;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

/// How many folders deep the files are read. A project is filed under the
/// same subfolders in the run's own folder, and the project list looks no
/// deeper than that.
pub(super) const DEPTH: usize = le_core::index::MAX_DEPTH - 2;

/// The most files one run looks at.
pub(super) const MAX_FILES: usize = 10_000;

/// Whole files kept in memory while their bytes are compared.
const KEPT: usize = 3;

/// Where a candidate is, and its content as it was read.
pub(super) struct Source {
    pub path: PathBuf,
    pub sha256: String,
    sketch: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Folder {
    pub source: PathBuf,
    /// The files that could be binaries, in name order.
    pub files: Vec<Candidate>,
    /// The same files in the same order.
    pub sources: Vec<Source>,
    /// Every other file, with why it is not taken for a binary.
    pub left_out: Vec<(String, String)>,
    /// WinOLS projects. Another command imports those.
    pub ols: usize,
    pub unread_folders: usize,
    /// Folders below [`DEPTH`], which were not opened.
    pub deeper_folders: usize,
}

impl Folder {
    /// About which share of the bytes of two files of one length are equal.
    pub(super) fn alike(&self, a: usize, b: usize) -> f64 {
        folder_sort::sketch_share(&self.sources[a].sketch, &self.sources[b].sketch)
    }
}

/// How far the work has come.
#[derive(Default)]
pub(super) struct Progress {
    pub found: AtomicUsize,
    pub checked: AtomicUsize,
    pub bytes: AtomicU64,
    pub compared: AtomicUsize,
}

/// An empty error means that the work was stopped.
fn cancelled(stop: &AtomicBool) -> Result<(), String> {
    if stop.load(Ordering::Acquire) { Err(String::new()) } else { Ok(()) }
}

/// Walk `source` as the project list walks the projects folder (no links, no
/// hidden entries, no project folders, not too deep) and read every file that
/// could be a binary.
pub(super) fn read(source: &Path, stop: &AtomicBool, progress: &Progress) -> Result<Folder, String> {
    let mut folder = Folder { source: source.into(), ..Default::default() };
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    let mut folders = vec![(source.to_path_buf(), String::new(), 0)];
    while let Some((dir, rel, depth)) = folders.pop() {
        cancelled(stop)?;
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if rel.is_empty() => return Err(format!("The folder {} could not be read: {e}", dir.display())),
            Err(_) => {
                folder.unread_folders += 1;
                continue;
            }
        };
        for entry in entries {
            let Ok((entry, kind)) = entry.and_then(|e| e.file_type().map(|kind| (e, kind))) else {
                folder.unread_folders += 1;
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
                if ext == EXTENSION {
                    continue;
                } else if depth < DEPTH {
                    folders.push((path, child, depth + 1));
                } else {
                    folder.deeper_folders += 1;
                }
            } else if !kind.is_file() {
                continue;
            } else if ext == "ols" {
                folder.ols += 1;
            } else if found.len() == MAX_FILES {
                return Err(format!("The folder holds more than {MAX_FILES} files. Choose a smaller folder."));
            } else {
                found.push((child, path));
                progress.found.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    found.sort();
    for (name, path) in found {
        cancelled(stop)?;
        match take(&path, progress) {
            Ok((size, modified, source)) => {
                folder.files.push(Candidate { name, size, modified });
                folder.sources.push(source);
            }
            Err(why) => folder.left_out.push((name, why)),
        }
        progress.checked.fetch_add(1, Ordering::Relaxed);
    }
    Ok(folder)
}

/// Read one file if it could be a binary, or say why it is not one.
fn take(path: &Path, progress: &Progress) -> Result<(u64, Option<i64>, Source), String> {
    let unread = |e: std::io::Error| format!("it could not be read: {e}");
    let meta = fs::metadata(path).map_err(unread)?;
    if meta.len() == 0 {
        return Err("the file is empty".into());
    }
    if meta.len() > MAX_ELEMENT_BYTES as u64 {
        return Err(format!("larger than {} MiB, the most a project holds", MAX_ELEMENT_BYTES >> 20));
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if let Some(container) = ContainerKind::from_file_name(&name) {
        return Err(format!("{}: a flash container, not a plain binary", container.label()));
    }
    match classify(path) {
        Kind::Image(FileFormat::Binary) => {}
        other => return Err(not_a_binary(other, path)),
    }
    let bytes = fsio::read_bounded(path, MAX_ELEMENT_BYTES as u64).map_err(unread)?;
    if bytes.is_empty() {
        return Err("the file is empty".into());
    }
    progress.bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
    let modified = meta.modified().ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok()).map(|since| since.as_secs() as i64);
    let source = Source { path: path.into(), sha256: fsio::sha256_hex(&bytes), sketch: folder_sort::sketch(&bytes) };
    Ok((bytes.len() as u64, modified, source))
}

fn not_a_binary(kind: Kind, path: &Path) -> String {
    match kind {
        Kind::Image(format) => format!("{} text: use New project for it", format.label()),
        Kind::Log => "a log or text file, not a binary".into(),
        Kind::Maps | Kind::Csv | Kind::Hosted(_) => "a map list or definition, not a binary".into(),
        Kind::PluginPackage => "a plugin package".into(),
        Kind::Project => "a project".into(),
        // The list already names the file.
        Kind::Unknown(why) => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let rest = why.strip_prefix(name.as_ref()).unwrap_or(&why).trim_start_matches([':', ' ']);
            rest.strip_prefix("The file ").map_or_else(|| rest.to_owned(), |end| format!("the file {end}"))
        }
    }
}

/// Sort the files that were read into projects. Rule 3 reads the likeliest
/// pairs again to measure them exactly.
pub(super) fn sort(folder: &Folder, subfolders: bool, stop: &AtomicBool, progress: &Progress) -> Result<Proposal, String> {
    let mut bytes = Bytes { folder, stop, progress, kept: Vec::new() };
    let proposal = folder_sort::propose(&folder.files, subfolders, &mut bytes);
    cancelled(stop)?;
    Ok(proposal)
}

struct Bytes<'a> {
    folder: &'a Folder,
    stop: &'a AtomicBool,
    progress: &'a Progress,
    /// The files read last, the latest at the end.
    kept: Vec<(usize, Arc<Vec<u8>>)>,
}

impl Bytes<'_> {
    /// The file as it was when the folder was read, or nothing.
    fn load(&mut self, file: usize) -> Option<Arc<Vec<u8>>> {
        if let Some(at) = self.kept.iter().position(|(kept, _)| *kept == file) {
            let entry = self.kept.remove(at);
            self.kept.push(entry);
        } else {
            let bytes = fsio::read_bounded(&self.folder.sources[file].path, MAX_ELEMENT_BYTES as u64).ok()?;
            if bytes.len() as u64 != self.folder.files[file].size {
                return None;
            }
            if self.kept.len() == KEPT {
                self.kept.remove(0);
            }
            self.kept.push((file, Arc::new(bytes)));
        }
        self.kept.last().map(|(_, bytes)| bytes.clone())
    }
}

impl Content for Bytes<'_> {
    fn estimate(&mut self, a: usize, b: usize) -> f64 {
        // Once stopped, no pair is worth a look: the sorting ends at once.
        if self.stop.load(Ordering::Relaxed) { 0.0 } else { self.folder.alike(a, b) }
    }

    fn share(&mut self, a: usize, b: usize) -> Option<f64> {
        if self.stop.load(Ordering::Acquire) {
            return None;
        }
        let sources = &self.folder.sources;
        if sources[a].sha256 == sources[b].sha256 {
            return Some(1.0);
        }
        let (x, y) = (self.load(a)?, self.load(b)?);
        self.progress.compared.fetch_add(1, Ordering::Relaxed);
        Some(le_core::compare::agreement(&x, &y, 0..x.len(), 0))
    }
}
