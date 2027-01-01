//! The `Deleted projects` folder: what [`delete_project`](super::delete_project)
//! put there, bringing one back, and removing one for good.
//!
//! Only this module removes a whole project, so it is narrow on purpose. It
//! takes the name of one folder, never a path, and acts only when that folder
//! is a real one directly inside `Deleted projects` whose name carries the
//! suffix `delete_project` adds. A link or junction, there or anywhere inside
//! the folder, is refused rather than followed. Nothing here decides what to
//! remove: the caller names each folder after asking the user.

use super::*;

const SUFFIX: &str = ".deleted-";
const DAY: i64 = 86_400;
/// A project nests two levels deep, so this only stops a runaway walk.
const MAX_DEPTH: usize = 32;

/// One project in `Deleted projects`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeletedProject {
    /// The folder's name inside `Deleted projects`: what [`restore`] and [`remove`] take.
    pub folder: String,
    /// The project's name, or its former folder name when that cannot be read.
    pub name: String,
    /// When it was deleted, in seconds since 1970 (UTC), from the folder's name.
    pub deleted_at: i64,
    /// Every file in the folder added up. `None` when it could not be read.
    pub size: Option<u64>,
    /// Whether the project file is still there, so that it can be restored.
    pub restorable: bool,
    /// Why the folder cannot be removed from here.
    pub problem: Option<String>,
}

impl DeletedProject {
    /// When it was deleted, as `YYYY-MM-DD HH:MM` (UTC).
    pub fn deleted_text(&self) -> String {
        fsio::format_utc(self.deleted_at)[..16].replace('T', " ")
    }

    /// Deleted more than `days` whole days before `now` (seconds since 1970).
    pub fn older_than(&self, days: u32, now: i64) -> bool {
        self.deleted_at < now.saturating_sub(i64::from(days) * DAY)
    }
}

/// The former folder name and the time in `<name>.ltproj.deleted-<UTC time>`,
/// with an optional `-<n>` after it. `None` for any other name, and for
/// anything that is not the name of a single folder.
fn parse(folder: &str) -> Option<(&str, i64)> {
    if folder.contains(['/', '\\', ':', '\0']) {
        return None;
    }
    let (project, stamp) = folder.rsplit_once(SUFFIX)?;
    let (stem, extension) = project.rsplit_once('.')?;
    if stem.is_empty() || !extension.eq_ignore_ascii_case(EXTENSION) {
        return None;
    }
    let time = match stamp.split_once('-') {
        Some((time, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => time,
        Some(_) => return None,
        None => stamp,
    };
    Some((project, parse_stamp(time)?))
}

/// `YYYYMMDDTHHMMSSZ` as seconds since 1970. An impossible date is refused.
fn parse_stamp(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    if b.len() != 16 || b[8] != b'T' || b[15] != b'Z' || !b[..8].iter().chain(&b[9..15]).all(u8::is_ascii_digit) {
        return None;
    }
    let part = |r: std::ops::Range<usize>| text[r].parse::<i64>().ok();
    let (y, m, d) = (part(0..4)?, part(4..6)?, part(6..8)?);
    // Days since 1970-01-01 (H. Hinnant's algorithm), the inverse of fsio's.
    let year = y - i64::from(m <= 2);
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let secs = days * DAY + part(9..11)? * 3600 + part(11..13)? * 60 + part(13..15)?;
    // Month 13, 30 February or 25:00 come back as another time.
    (fsio::format_utc(secs).replace([':', '-'], "") == text).then_some(secs)
}

fn refused(path: &Path, reason: &str) -> Error {
    Error::Invalid { path: path.to_path_buf(), reason: reason.into() }
}

/// The `Deleted projects` folder.
struct Bin {
    /// As the user would write it, for reaching the folder and for messages.
    path: PathBuf,
    /// With every link on the way followed, to compare with.
    resolved: PathBuf,
}

/// `Deleted projects` under `projects_root`. `None` when there is none.
fn bin(projects_root: &Path) -> Result<Option<Bin>, Error> {
    let path = projects_root.join(DELETED_DIR);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_at(&path)(e)),
    };
    // A junction counts as a link here, not as a folder.
    if meta.is_symlink() || !meta.is_dir() {
        return Err(refused(&path, "it must be a folder, not a link or a file"));
    }
    let resolved = path.canonicalize().map_err(io_at(&path))?;
    Ok(Some(Bin { path, resolved }))
}

/// The path of `folder`, once it is known to be a real folder directly inside
/// `bin` with a deleted project's name.
fn child(bin: &Bin, folder: &str) -> Result<PathBuf, Error> {
    if parse(folder).is_none() {
        return Err(refused(&bin.path, &format!("“{folder}” is not a deleted project")));
    }
    let path = bin.path.join(folder);
    let meta = fs::symlink_metadata(&path).map_err(io_at(&path))?;
    if meta.is_symlink() || !meta.is_dir() {
        return Err(refused(&path, "it is a link or a file, not a deleted project"));
    }
    let resolved = path.canonicalize().map_err(io_at(&path))?;
    if resolved.parent() != Some(bin.resolved.as_path()) {
        return Err(refused(&path, "it leads out of the Deleted projects folder"));
    }
    Ok(path)
}

fn existing(projects_root: &Path, folder: &str) -> Result<PathBuf, Error> {
    match bin(projects_root)? {
        Some(bin) => child(&bin, folder),
        None => Err(refused(&projects_root.join(DELETED_DIR), "there are no deleted projects")),
    }
}

/// Walk the whole folder without following anything. Returns its size and the
/// files marked read-only. Any link refuses the folder.
fn survey(dir: &Path, depth: usize, read_only: &mut Vec<PathBuf>) -> Result<u64, Error> {
    if depth > MAX_DEPTH {
        return Err(refused(dir, "folders nested deeper than a project's are"));
    }
    let mut size = 0u64;
    for entry in fs::read_dir(dir).map_err(io_at(dir))? {
        let entry = entry.map_err(io_at(dir))?;
        let path = entry.path();
        // Of the entry itself: a link is not followed.
        let meta = fs::symlink_metadata(&path).map_err(io_at(&path))?;
        if meta.is_symlink() {
            return Err(refused(&path, "the folder holds a link, so it is not removed (it could lead anywhere)"));
        }
        if meta.is_dir() {
            size = size.saturating_add(survey(&path, depth + 1, read_only)?);
        } else {
            size = size.saturating_add(meta.len());
            if meta.permissions().readonly() {
                read_only.push(path);
            }
        }
    }
    Ok(size)
}

fn project_name(dir: &Path) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Named {
        name: String,
    }
    let bytes = fsio::read_confined(dir, &dir.join(MANIFEST), limits::MAX_PROJECT_JSON_BYTES).ok()?;
    serde_json::from_slice::<Named>(&bytes).ok().map(|n| n.name).filter(|n| !n.trim().is_empty())
}

fn has_manifest(dir: &Path) -> bool {
    fs::symlink_metadata(dir.join(MANIFEST)).is_ok_and(|m| m.is_file())
}

/// The deleted projects of `projects_root`, the last deleted first. Anything
/// else in the folder is left out. Reads every folder, so not on the UI thread.
pub fn list(projects_root: &Path) -> Result<Vec<DeletedProject>, Error> {
    let Some(bin) = bin(projects_root)? else { return Ok(Vec::new()) };
    let mut found = Vec::new();
    for entry in fs::read_dir(&bin.path).map_err(io_at(&bin.path))? {
        let entry = entry.map_err(io_at(&bin.path))?;
        let Ok(folder) = entry.file_name().into_string() else { continue };
        let Some((former, deleted_at)) = parse(&folder) else { continue };
        let Ok(dir) = child(&bin, &folder) else { continue };
        let (size, problem) = match survey(&dir, 0, &mut Vec::new()) {
            Ok(size) => (Some(size), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let name = project_name(&dir).unwrap_or_else(|| former[..former.len() - EXTENSION.len() - 1].to_string());
        found.push(DeletedProject { name, deleted_at, size, restorable: has_manifest(&dir), problem, folder });
    }
    found.sort_by(|a, b| b.deleted_at.cmp(&a.deleted_at).then_with(|| a.folder.cmp(&b.folder)));
    Ok(found)
}

/// Move a deleted project back into `projects_root` under its former folder
/// name, or a numbered one when that is taken. Returns where it went.
pub fn restore(projects_root: &Path, folder: &str) -> Result<PathBuf, Error> {
    let dir = existing(projects_root, folder)?;
    if !has_manifest(&dir) {
        return Err(Error::NotAProject(dir));
    }
    let (former, _) = parse(folder).ok_or_else(|| refused(&dir, "it is not a deleted project"))?;
    let stem = &former[..former.len() - EXTENSION.len() - 1];
    let mut n = 1;
    let dest = loop {
        let name = if n == 1 { former.to_string() } else { format!("{stem} ({n}).{EXTENSION}") };
        let dest = projects_root.join(name);
        // Of the name itself: a broken link takes the name too.
        match fs::symlink_metadata(&dest) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => break dest,
            Err(e) => return Err(io_at(&dest)(e)),
            Ok(_) => n += 1,
        }
    };
    // Should the name be taken in this instant, a folder with anything in it
    // makes the move fail. It is never replaced.
    fs::rename(&dir, &dest).map_err(io_at(&dir))?;
    Ok(dest)
}

/// Remove a deleted project for good. This cannot be undone, so the caller
/// must have shown the user this very folder and had a yes. The whole folder is
/// looked through first, and nothing is removed when any of it is refused.
pub fn remove(projects_root: &Path, folder: &str) -> Result<(), Error> {
    let dir = existing(projects_root, folder)?;
    let mut read_only = Vec::new();
    survey(&dir, 0, &mut read_only)?;
    // Looking through a large folder takes a while. Check again that the
    // name still leads to a real folder in the bin before anything is changed.
    let dir = existing(projects_root, folder)?;
    // Windows does not delete a read-only file. Elsewhere the folder decides.
    #[cfg(windows)]
    for path in &read_only {
        let meta = fs::symlink_metadata(path).map_err(io_at(path))?;
        if meta.is_symlink() {
            return Err(refused(path, "it became a link while the folder was looked through"));
        }
        let mut permissions = meta.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions).map_err(io_at(path))?;
    }
    // The project file goes first, so a removal that stops halfway never
    // leaves something that looks whole enough to restore.
    let manifest = dir.join(MANIFEST);
    match fs::remove_file(&manifest) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(io_at(&manifest)(e)),
        _ => {}
    }
    // The standard library's walk does not follow a link swapped in meanwhile.
    fs::remove_dir_all(&dir).map_err(io_at(&dir))
}

#[cfg(test)]
mod tests;
