//! Use the format of this installation. The release feed never specifies
//! commands, command-line arguments, local paths or a different installer.
use super::catalogue::{File, Source};
use super::progress;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::time::{Duration, Instant};
use tempfile::{NamedTempFile, TempPath};

const MARKER: &str = concat!("LlandowEditor-release:", env!("LE_BUILD_VERSION"), ":");
const PACKAGE: &str = concat!("LlandowEditor-package:", env!("LE_BUILD_PACKAGE"), ":");

pub(super) struct Installation {
    pub path: PathBuf,
    pub format: &'static str,
}

impl Installation {
    pub fn current() -> Result<Self, String> {
        let path = std::env::current_exe().map_err(|e| e.to_string())?;
        #[cfg(windows)]
        {
            if env!("LE_BUILD_PACKAGE") == "msi" {
                if let Ok(cache) = installer_path(&path) {
                    let _ = fs::remove_file(cache);
                }
                return Ok(Self { path, format: "msi" });
            }
            clear_previous(&path);
            Ok(Self { path, format: "exe" })
        }
        #[cfg(target_os = "macos")]
        if let Some(bundle) = path.ancestors().nth(3)
            && bundle.extension().is_some_and(|s| s == "app")
            && path.starts_with(bundle.join("Contents/MacOS"))
        {
            return Ok(Self { path: bundle.to_owned(), format: "dmg" });
        }
        #[cfg(target_os = "linux")]
        {
            if let (Some(image), Some(dir)) = (std::env::var_os("APPIMAGE"), std::env::var_os("APPDIR")) {
                let image = PathBuf::from(image);
                let mut header = [0; 11];
                if image.is_absolute()
                    && !image.is_symlink()
                    && path.starts_with(dir)
                    && fs::File::open(&image).and_then(|mut f| f.read_exact(&mut header)).is_ok()
                    && &header[..4] == b"\x7fELF"
                    && &header[8..10] == b"AI"
                {
                    return Ok(Self { path: image, format: "appimage" });
                }
                return Err("Could not identify the installed AppImage.".into());
            }
            if path.starts_with("/usr/bin") || path.starts_with("/usr/lib") {
                return Err("Use the system package manager for this editor installation.".into());
            }
        }
        #[cfg(not(windows))]
        Ok(Self { path, format: "bin" })
    }

    pub fn download(&self, file: &File, source: &impl Source, active: impl Fn() -> bool) -> Result<TempPath, String> {
        let portable = matches!(self.format, "exe" | "bin" | "appimage");
        let mut stage = if portable {
            NamedTempFile::new_in(self.path.parent().ok_or("Missing installation folder.")?)
        } else {
            tempfile::Builder::new().prefix("llandoweditor-").suffix(&format!(".{}", self.format)).tempfile()
        }
        .map_err(|e| format!("Cannot stage the editor update. {e}"))?;
        // The launch notice shows this figure. Nothing else reads it.
        let mut out = progress::Counted { out: &mut stage, total: file.size, written: 0, shown: progress::done };
        file.download(source, &mut out, active)?;
        stage.as_file().sync_all().map_err(|e| e.to_string())?;
        let stage = stage.into_temp_path();
        if matches!(self.format, "exe" | "bin")
            && (!contains(&stage, format!("LlandowEditor-release:{}:", file.version).as_bytes()).map_err(|e| e.to_string())?
                || !contains(&stage, PACKAGE.as_bytes()).map_err(|e| e.to_string())?)
        {
            return Err("The downloaded editor has the wrong version.".into());
        }
        Ok(stage)
    }

    pub fn apply(&self, stage: TempPath, file: &File) -> Result<Option<Pending>, String> {
        let mut source = fs::File::open(&stage).map_err(|e| e.to_string())?;
        if stage.is_symlink() || !matches_digest(&mut source, &file.sha256, file.size).map_err(|e| e.to_string())? {
            return Err("The staged update has changed. Nothing installed.".into());
        }
        drop(source);
        #[cfg(target_os = "macos")]
        if self.format == "dmg" {
            super::macos::install(&stage, &self.path, &file.version)?;
            return Ok(None);
        }
        #[cfg(windows)]
        if self.format == "msi" {
            return Ok(Some(Pending {
                stage,
                cache: installer_path(&self.path).map_err(|e| e.to_string())?,
                digest: file.sha256.clone(),
                size: file.size,
            }));
        }
        if self.path.is_symlink() || (self.format != "appimage" && !contains(&self.path, MARKER.as_bytes()).map_err(|e| e.to_string())?) {
            return Err("The installed editor has changed. Restart to check again.".into());
        }
        replace(stage, &self.path).map_err(|e| format!("Could not replace the editor. {e}"))?;
        Ok(None)
    }
}

fn matches_digest(source: &mut fs::File, digest: &str, size: u64) -> io::Result<bool> {
    let mut hash = Sha256::new();
    Ok(io::copy(&mut source.take(size + 1), &mut hash)? == size && hex::encode(hash.finalize()) == digest)
}

// Keep an overlap so even a version marker split across reads is recognised.
fn contains(path: &Path, marker: &[u8]) -> io::Result<bool> {
    let mut f = fs::File::open(path)?;
    let mut chunk = vec![0; 128 * 1024];
    let mut start = 0;
    loop {
        let n = f.read(&mut chunk[start..])?;
        if n == 0 {
            return Ok(false);
        }
        let end = start + n;
        if memchr::memmem::find(&chunk[..end], marker).is_some() {
            return Ok(true);
        }
        start = end.min(marker.len() - 1);
        chunk.copy_within(end - start..end, 0);
    }
}

#[cfg(unix)]
fn replace(stage: TempPath, target: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(target)?.permissions().mode() & 0o777;
    fs::set_permissions(&stage, fs::Permissions::from_mode(mode))?;
    stage.persist(target).map_err(|e| e.error)
}

/// The release an editor image says it is. The same words also occur in the
/// image without a version after them.
#[cfg(windows)]
pub(super) fn release_of(path: &Path) -> Option<String> {
    const START: &[u8] = b"LlandowEditor-release:";
    let image = fs::read(path).ok()?;
    memchr::memmem::find_iter(&image, START).find_map(|at| {
        let rest = &image[at + START.len()..];
        let end = rest.iter().take(32).position(|&b| b == b':')?;
        let version = std::str::from_utf8(&rest[..end]).ok()?;
        semver::Version::parse(version).is_ok().then(|| version.to_owned())
    })
}

#[cfg(windows)]
pub(super) fn previous_path(target: &Path) -> PathBuf {
    target.with_extension("exe.llandow-previous")
}

/// How long the new editor may be held by another program before the update is
/// given up. The editor does not open then, so waiting is the better choice.
#[cfg(windows)]
pub(super) const PATIENCE: Duration = Duration::from_secs(12);
#[cfg(windows)]
const PAUSE: Duration = Duration::from_millis(100);

/// Put the staged editor in the place of the one at `target`, which may be running.
///
/// The old editor gets a second name, `previous`, and the new one is then
/// renamed over the installed name. Windows refuses that rename for a running
/// program with one name, and allows it for one that keeps another. Where the
/// second name cannot be made, the old editor is moved aside and the new one
/// moved in, which leaves a short moment without an installed editor.
///
/// What a stop leaves on disk, and what the next start does about it:
///
/// | Stopped after | Installed name | `previous` | Staged file | Next start |
/// | --- | --- | --- | --- | --- |
/// | waiting for the files | old | none | left | Old editor opens and updates again. |
/// | link | old | old, the same file | left | Old editor removes the second name and updates again. |
/// | link, rename | new | old | gone | New editor removes the old one. |
/// | link, rename, removal | new | none | gone | Nothing is left to do. |
/// | fallback: link refused | old | none | left | Old editor opens and updates again. |
/// | fallback: old moved aside | **none** | old | left | Nothing to start. The download installs it again, or rename `previous`. |
/// | fallback: new moved in | new | old | gone | New editor removes the old one. |
/// | fallback: old put back | old | none | left | Old editor opens and updates again. |
///
/// A staged file that is left is removed by [`remove_stale_stages`] after a day.
#[cfg(windows)]
pub(super) fn replace(stage: TempPath, target: &Path) -> io::Result<()> {
    replace_with(stage, target, PATIENCE, |target, previous| fs::hard_link(target, previous))
}

#[cfg(windows)]
fn replace_with(stage: TempPath, target: &Path, patience: Duration, link: impl Fn(&Path, &Path) -> io::Result<()>) -> io::Result<()> {
    let previous = previous_path(target);
    // A stopped update can leave a second name of the installed editor here.
    clear_previous(target);
    // Never clobber another file, or the image of an editor that still runs.
    if previous.try_exists()? {
        return Err(io::Error::other(
            "Another Llandow Editor window from before the last update is still open. Close it, then start the editor again.",
        ));
    }
    // A staged file is marked temporary until it is kept. Removed again on drop.
    let stage = TempPath::try_from_path(stage.keep().map_err(|e| e.error)?)?;
    let until = Instant::now() + patience;
    wait_until_movable(&stage, until)?;
    wait_until_movable(target, until)?;
    // Windows does not rename over a read-only file. The new one never is.
    if fs::metadata(target)?.permissions().readonly() {
        let _ = fs::set_permissions(target, fs::metadata(&stage)?.permissions());
    }
    if !rename_over(&stage, target, &previous, until, link)? {
        move_aside(stage, target, &previous, until)?;
    }
    // Running images generally stay locked until the next launch.
    remove_previous(&previous, target);
    Ok(())
}

/// Why this file cannot be renamed now, asked without renaming it. A running
/// program can be. A file that another program holds open without sharing its
/// deletion cannot: that is a sharing violation, and passes.
#[cfg(windows)]
fn movable(path: &Path) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    fs::File::options().access_mode(DELETE).share_mode(7).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path).map(drop)
}

#[cfg(windows)]
fn held(e: &io::Error) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    e.raw_os_error() == Some(ERROR_SHARING_VIOLATION)
}

/// A virus scanner reads a new program for some seconds after it is written.
#[cfg(windows)]
pub(super) fn wait_until_movable(path: &Path, until: Instant) -> io::Result<()> {
    loop {
        match movable(path) {
            Err(e) if held(&e) && Instant::now() < until => std::thread::sleep(PAUSE),
            result => return result,
        }
    }
}

/// Give the old editor its second name and rename the new one over the
/// installed name. `false` when that cannot be done here, with the installed
/// editor and the staged one as they were.
#[cfg(windows)]
fn rename_over(
    stage: &Path,
    target: &Path,
    previous: &Path,
    until: Instant,
    link: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<bool> {
    // Failures while nobody holds either file. Some, because a scanner can let
    // go between the failure and the question.
    let mut unexplained = 0;
    loop {
        // Another editor that starts now clears the second name away again.
        let linked = if previous.exists() { Ok(()) } else { link(target, previous) };
        if linked.and_then(|()| fs::rename(stage, target)).is_ok() {
            return Ok(true);
        }
        // The rename reports a held target as "access denied", as it does a
        // running one without a second name. Only the question tells them apart.
        let holder = [stage, target].into_iter().find_map(|path| movable(path).err().filter(held));
        match holder {
            Some(e) if Instant::now() >= until => {
                unlink(previous, target);
                return Err(e);
            }
            Some(_) => unexplained = 0,
            None if unexplained == 9 => {
                unlink(previous, target);
                return Ok(false);
            }
            None => unexplained += 1,
        }
        std::thread::sleep(PAUSE);
    }
}

/// Take the second name away again. Never the only one.
#[cfg(windows)]
fn unlink(previous: &Path, target: &Path) {
    if target.exists() {
        let _ = fs::remove_file(previous);
    }
}

/// The fallback: move the installed file aside, then the staged one into its place.
#[cfg(windows)]
fn move_aside(mut stage: TempPath, target: &Path, previous: &Path, until: Instant) -> io::Result<()> {
    loop {
        // Nothing is moved until both can be, so that the moment without an
        // installed editor is not opened for an attempt that must fail.
        wait_until_movable(&stage, until)?;
        wait_until_movable(target, until)?;
        let why = match fs::rename(target, previous) {
            Ok(()) => match stage.persist_noclobber(target) {
                Ok(()) => return Ok(()),
                Err(e) => match put_back(e.path, previous, target, &e.error, Duration::from_secs(5))? {
                    Some(again) => {
                        stage = again;
                        e.error
                    }
                    None => return Ok(()),
                },
            },
            Err(e) => e,
        };
        if !held(&why) || Instant::now() >= until {
            return Err(why);
        }
        std::thread::sleep(PAUSE);
    }
}

/// Nothing is installed. Put the old editor back and return the staged one, or
/// install the staged one after all and return `None`. When neither can be done
/// both files stay, and the error says where they are.
#[cfg(windows)]
fn put_back(mut stage: TempPath, previous: &Path, target: &Path, why: &io::Error, patience: Duration) -> io::Result<Option<TempPath>> {
    let until = Instant::now() + patience;
    loop {
        // Another program put a file here. It is not ours to replace.
        if target.exists() {
            return Err(io::Error::other(why.to_string()));
        }
        let Err(restore) = fs::rename(previous, target) else { return Ok(Some(stage)) };
        match stage.persist_noclobber(target) {
            Ok(()) => return Ok(None),
            Err(e) => stage = e.path,
        }
        if Instant::now() >= until {
            stage.disable_cleanup(true);
            return Err(io::Error::other(format!(
                "{why} The editor could not be put back either. {restore} Rename \"{}\" to \"{}\". The earlier editor is \"{}\".",
                stage.display(),
                target.display(),
                previous.display()
            )));
        }
        std::thread::sleep(PAUSE);
    }
}

/// Remove the previous image a completed swap left, or the second name of the
/// installed editor a stopped one did. Any other file is not ours, and an image
/// without an installed editor beside it may be the only one there is.
#[cfg(windows)]
fn clear_previous(target: &Path) {
    let previous = previous_path(target);
    if target.is_file() && previous.is_file() && contains(&previous, b"LlandowEditor-release:").unwrap_or(false) {
        remove_previous(&previous, target);
    }
}

/// A read-only previous image would otherwise stay and block the next update.
/// It takes the permissions of the new one, which is never read-only.
#[cfg(windows)]
fn remove_previous(previous: &Path, installed: &Path) {
    if fs::remove_file(previous).is_err()
        && let Ok(new) = fs::metadata(installed)
        && fs::set_permissions(previous, new.permissions()).is_ok()
    {
        let _ = fs::remove_file(previous);
    }
}

/// Remove the staged files a stopped editor left in a folder this program owns.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn remove_stale_stages(dir: &Path) {
    use std::os::windows::fs::OpenOptionsExt;
    // Not every writer holds the update lock, so a recent file may be in use.
    const LEFT_BEHIND: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        // `NamedTempFile` names a staged file ".tmp" and six letters or digits.
        let staged = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix(".tmp"))
            .is_some_and(|rest| rest.len() == 6 && rest.bytes().all(|b| b.is_ascii_alphanumeric()));
        let old = staged
            && entry
                .metadata()
                .is_ok_and(|meta| meta.is_file() && meta.modified().is_ok_and(|at| at.elapsed().is_ok_and(|age| age > LEFT_BEHIND)));
        // Sharing nothing fails while anyone else has the file open.
        if old && fs::File::options().read(true).share_mode(0).open(entry.path()).is_ok() {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// The same for the program's folder, which is ours only when `running` is
/// installed there. A copy run from anywhere else touches nothing.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn remove_installed_stages(running: &Path, home: &Path) {
    let folder = |path: &Path| path.parent().and_then(|dir| dir.canonicalize().ok());
    if let Some(dir) = folder(home)
        && folder(running).as_ref() == Some(&dir)
    {
        remove_stale_stages(&dir);
    }
}

/// Installers run only after the last project and window have closed.
pub(super) struct Pending {
    #[cfg(windows)]
    stage: TempPath,
    #[cfg(windows)]
    cache: PathBuf,
    #[cfg(windows)]
    digest: String,
    #[cfg(windows)]
    size: u64,
}

#[cfg(windows)]
fn installer_path(exe: &Path) -> io::Result<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("Missing local application data folder."))?;
    let id = le_core::project::fsio::sha256_hex(exe.as_os_str().as_encoded_bytes());
    Ok(PathBuf::from(local).join("LlandowEditor").join("updates").join(format!("{id}.msi")))
}

impl Pending {
    pub fn launch(self) -> io::Result<()> {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // One local cache entry per installation. The next launch removes it.
            // TEMP and LOCALAPPDATA can be on different drives.
            let dir = self.cache.parent().unwrap();
            fs::create_dir_all(dir)?;
            let mut copy = NamedTempFile::new_in(dir)?;
            io::copy(&mut fs::File::open(&self.stage)?.take(self.size + 1), &mut copy)?;
            copy.as_file().sync_all()?;
            drop(copy.persist(&self.cache).map_err(|e| e.error)?);
            // Recheck the staged file with writers and deletes excluded through handoff.
            let mut source = fs::File::options().read(true).share_mode(1).open(&self.cache)?;
            if !matches_digest(&mut source, &self.digest, self.size)? {
                return Err(io::Error::other("Installer changed after download."));
            }
            let system =
                PathBuf::from(std::env::var_os("SystemRoot").ok_or_else(|| io::Error::other("Missing Windows folder."))?).join("System32");
            std::process::Command::new(system.join("msiexec.exe"))
                .current_dir(system)
                .arg("/package")
                .arg(&self.cache)
                .args(["/passive", "/norestart"])
                .spawn()?;
        }
        Ok(())
    }
}

#[cfg(all(windows, test))]
mod tests;
