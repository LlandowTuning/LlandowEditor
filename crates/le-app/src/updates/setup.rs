//! On Windows the editor is an installed program. The file people download is
//! the editor itself: started from anywhere else, it copies itself into one
//! folder for this Windows user, adds its shortcuts and its entry in Installed
//! apps, starts that copy and has it remove the downloaded one. Every later
//! launch runs from that folder, where the launch update replaces it in place.
use super::install;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Set by tests and release checks that run a build where it lies. Nothing is installed.
pub(super) const IN_PLACE: &str = "LLANDOW_EDITOR_IN_PLACE";
/// The copy that installed this editor and started it. Removed once it has exited.
pub(super) const SOURCE: &str = "LLANDOW_EDITOR_SETUP";
const NAME: &str = "LlandowEditor";
const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\LlandowEditor";
pub(crate) const UNINSTALL: &str = "--uninstall";

/// Where the editor lives for this Windows user.
pub(super) fn home() -> Option<PathBuf> {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    local.is_absolute().then(|| local.join("Programs").join(NAME).join("LlandowEditor.exe"))
}

fn same(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a.as_os_str().eq_ignore_ascii_case(b.as_os_str()),
    }
}

impl super::Launch {
    /// For a start that is about to be handed to the open editor, and so never
    /// reaches [`settle`]. When a download has just installed this copy, removes
    /// that download and returns what to tell the user.
    pub(crate) fn installed_while_open() -> Option<String> {
        let source = take_source()?;
        let (running, home) = (std::env::current_exe().ok()?, home()?);
        let (downloads, desktop) = download_folders();
        installed_while_open(Some(source), &running, &home, downloads.as_deref(), desktop.as_deref())
    }
}

fn installed_while_open(
    source: Option<PathBuf>,
    running: &Path,
    home: &Path,
    downloads: Option<&Path>,
    desktop: Option<&Path>,
) -> Option<String> {
    let source = source.filter(|_| same(running, home))?;
    remove_source(&source, home, downloads, desktop);
    Some(format!(
        "LlandowEditor {} is installed. It starts the next time the editor is opened: close the editor that is already open, then open it again.",
        crate::BUILD
    ))
}

pub(super) enum Settled {
    /// This is the installed editor, or a build asked to run where it lies.
    Here,
    /// The editor is installed at this path. Start it in place of this copy.
    Moved(PathBuf),
    Failed(String),
}

/// The download that started this editor, read once. A later start of this
/// program, after an update or to try another renderer, must not inherit it and
/// delete whatever lies at that path by then.
fn take_source() -> Option<PathBuf> {
    let source = std::env::var_os(SOURCE)?;
    // SAFETY: this module is built for Windows only, where changing the
    // environment is sound while other threads run.
    unsafe { std::env::remove_var(SOURCE) };
    Some(PathBuf::from(source))
}

/// Called before anything opens, with the path of the running editor.
pub(super) fn settle(running: &Path) -> Settled {
    if std::env::var_os(IN_PLACE).is_some() {
        return Settled::Here;
    }
    let Some(home) = home() else { return Settled::Here };
    if same(running, &home) {
        if let Some(source) = take_source() {
            let home = home.clone();
            // The copy that started this one is still exiting.
            let _ = std::thread::Builder::new().name("setup cleanup".into()).spawn(move || {
                let (downloads, desktop) = download_folders();
                remove_source(&source, &home, downloads.as_deref(), desktop.as_deref());
            });
        }
        let _ = register(&home);
        return Settled::Here;
    }
    super::progress::say("Installing LlandowEditor...");
    match install(running, &home) {
        Ok(()) => Settled::Moved(home),
        Err(e) => Settled::Failed(format!("LlandowEditor could not be installed in {}. {e}", home.parent().unwrap_or(&home).display())),
    }
}

fn install(from: &Path, home: &Path) -> Result<(), String> {
    let dir = home.parent().ok_or("Missing installation folder.")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if !keeps_installed(home) {
        let mut stage = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        io::copy(&mut fs::File::open(from).map_err(|e| e.to_string())?, &mut stage).map_err(|e| e.to_string())?;
        stage.as_file().sync_all().map_err(|e| e.to_string())?;
        let stage = stage.into_temp_path();
        if home.try_exists().map_err(|e| e.to_string())? {
            install::replace(stage, home).map_err(|e| e.to_string())?;
        } else {
            publish(stage, home)?;
        }
    }
    // The editor works without these. A later launch writes the entry again.
    let _ = shortcuts(home);
    let _ = register(home);
    Ok(())
}

/// Move the first editor into its empty place. A virus scanner can still hold the
/// file that was just written, so wait for it as an update does.
fn publish(stage: tempfile::TempPath, home: &Path) -> Result<(), String> {
    install::wait_until_movable(&stage, std::time::Instant::now() + install::PATIENCE).map_err(|e| e.to_string())?;
    stage.persist_noclobber(home).map_err(|e| e.error.to_string())
}

/// An installed editor that is this version or newer stays. An older download does not put it back.
fn keeps_installed(home: &Path) -> bool {
    let (Some(theirs), Ok(mine)) = (install::release_of(home), semver::Version::parse(crate::BUILD)) else { return false };
    semver::Version::parse(&theirs).is_ok_and(|theirs| theirs.cmp_precedence(&mine).is_ge())
}

/// Where a browser leaves a download, and where people keep one they mean to run.
fn download_folders() -> (Option<PathBuf>, Option<PathBuf>) {
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Downloads};
    (known_folder(&FOLDERID_Downloads), known_folder(&FOLDERID_Desktop))
}

/// An editor kept anywhere else, such as on a USB stick or a network share that
/// installs several computers, is not this computer's to delete.
fn may_delete(source: &Path, downloads: Option<&Path>, desktop: Option<&Path>) -> bool {
    // Windows names match without regard to case.
    let parts = |path: &Path| path.components().map(|part| part.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>();
    if source.components().any(|part| part == std::path::Component::ParentDir) {
        return false;
    }
    let source = parts(source);
    [downloads, desktop].into_iter().flatten().map(parts).any(|folder| source.len() > folder.len() && source.starts_with(&folder))
}

/// Only ever a downloaded editor image, and never the installed one.
fn remove_source(source: &Path, home: &Path, downloads: Option<&Path>, desktop: Option<&Path>) {
    if same(source, home) || !source.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
        return;
    }
    if !source.is_file() || install::release_of(source).is_none() {
        return;
    }
    // Where the files really are: a link in Downloads can lead to a share.
    let real = |path: &Path| path.canonicalize().ok();
    let (downloads, desktop) = (downloads.and_then(real), desktop.and_then(real));
    if !real(source).is_some_and(|source| may_delete(&source, downloads.as_deref(), desktop.as_deref())) {
        return;
    }
    for _ in 0..100 {
        if !source.is_file() {
            return;
        }
        if fs::remove_file(source).is_ok() {
            let _ = fs::remove_file(install::previous_path(source));
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The user's own Start menu and desktop, wherever Windows keeps them (a
/// desktop can live in a synchronised folder).
fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: the returned string is NUL-terminated and freed here.
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let folder = PathBuf::from(std::ffi::OsString::from_wide(path.as_wide()));
        CoTaskMemFree(Some(path.as_ptr().cast()));
        folder.is_absolute().then_some(folder)
    }
}

fn start_menu() -> Option<PathBuf> {
    Some(known_folder(&windows::Win32::UI::Shell::FOLDERID_Programs)?.join("LlandowEditor.lnk"))
}

fn desktop() -> Option<PathBuf> {
    Some(known_folder(&windows::Win32::UI::Shell::FOLDERID_Desktop)?.join("LlandowEditor.lnk"))
}

/// Where a shortcut starts the editor. A file saved by a relative name, or from
/// a dialog that opens there, must not land in the folder that removal cleans.
fn working_folder() -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_Documents, FOLDERID_Profile};
    known_folder(&FOLDERID_Documents).or_else(|| known_folder(&FOLDERID_Profile))
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    text.encode_wide().chain([0]).collect()
}

fn shortcuts(home: &Path) -> Result<(), String> {
    let links: Vec<PathBuf> =
        [start_menu(), desktop()].into_iter().flatten().filter(|link| link.parent().is_some_and(Path::is_dir)).collect();
    let home = home.to_owned();
    // Its own thread, so that the window's thread chooses its own COM apartment later.
    std::thread::Builder::new()
        .name("setup shortcuts".into())
        .spawn(move || links.iter().try_for_each(|link| shortcut(&home, link)))
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "Could not create the shortcuts.".to_string())?
}

fn shortcut(home: &Path, link: &Path) -> Result<(), String> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{Interface, PCWSTR};
    let (target, file) = (wide(home.as_os_str()), wide(link.as_os_str()));
    let folder = working_folder().map(|folder| wide(folder.as_os_str()));
    let about = wide("Llandow Editor".as_ref());
    // SAFETY: COM is initialised and released on this thread around the calls,
    // and every string is NUL-terminated and outlives its call.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(|e| e.to_string())?;
        let made = (|| -> windows::core::Result<()> {
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shell.SetPath(PCWSTR(target.as_ptr()))?;
            if let Some(folder) = &folder {
                shell.SetWorkingDirectory(PCWSTR(folder.as_ptr()))?;
            }
            shell.SetDescription(PCWSTR(about.as_ptr()))?;
            shell.SetIconLocation(PCWSTR(target.as_ptr()), 0)?;
            shell.cast::<IPersistFile>()?.Save(PCWSTR(file.as_ptr()), true)
        })();
        CoUninitialize();
        made.map_err(|e| e.to_string())
    }
}

/// The entry in Installed apps. Written for this user only.
fn register(home: &Path) -> Result<(), String> {
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegSetValueExW,
    };
    use windows::core::PCWSTR;
    let folder = home.parent().unwrap_or(home);
    let quoted = format!("\"{}\"", home.display());
    let size = fs::metadata(home).map(|m| (m.len() / 1024) as u32).unwrap_or(0);
    let texts = [
        ("DisplayName", "LlandowEditor".to_string()),
        ("DisplayVersion", crate::BUILD.to_string()),
        ("Publisher", "Llandow Tuning".to_string()),
        ("InstallLocation", folder.display().to_string()),
        ("DisplayIcon", home.display().to_string()),
        ("UninstallString", format!("{quoted} {UNINSTALL}")),
        ("URLInfoAbout", "https://llandoweditor.tuning.wales".to_string()),
    ];
    let numbers = [("NoModify", 1u32), ("NoRepair", 1), ("EstimatedSize", size)];
    let key_name = wide(KEY.as_ref());
    // SAFETY: the key handle is closed below, and every buffer outlives its call.
    unsafe {
        let mut key = HKEY::default();
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key_name.as_ptr()),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
        .ok()
        .map_err(|e| e.to_string())?;
        let mut result = Ok(());
        for (name, value) in &texts {
            let (name, value) = (wide(name.as_ref()), wide(value.as_ref()));
            let bytes = std::slice::from_raw_parts(value.as_ptr().cast::<u8>(), value.len() * 2);
            result = result.and(RegSetValueExW(key, PCWSTR(name.as_ptr()), None, REG_SZ, Some(bytes)).ok());
        }
        for (name, value) in &numbers {
            let name = wide(name.as_ref());
            result = result.and(RegSetValueExW(key, PCWSTR(name.as_ptr()), None, REG_DWORD, Some(&value.to_le_bytes())).ok());
        }
        let _ = RegCloseKey(key);
        result.map_err(|e| e.to_string())
    }
}

fn unregister() {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};
    use windows::core::PCWSTR;
    let key = wide(KEY.as_ref());
    // SAFETY: a NUL-terminated key name that outlives the call.
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()));
    }
}

/// Whether an editor is open. Each Workspace, of whatever profile, holds the
/// `desktop.lock` in its own folder under `workspace` while it runs.
fn editor_open(workspace: &Path) -> bool {
    let Ok(profiles) = fs::read_dir(workspace) else { return false };
    profiles.flatten().any(|profile| {
        let lock = fs::File::options().read(true).write(true).open(profile.path().join("desktop.lock"));
        lock.is_ok_and(|lock| lock.try_lock().is_err())
    })
}

/// Take the editor off this computer. Projects and settings are the user's and stay.
pub(crate) fn uninstall() -> Result<(), String> {
    let running = std::env::current_exe().map_err(|e| e.to_string())?;
    let home = home().ok_or("Cannot find the installation folder.")?;
    if !same(&running, &home) {
        return Err("This copy of LlandowEditor is not the installed one.".into());
    }
    let answer = rfd::MessageDialog::new()
        .set_title("Remove LlandowEditor")
        .set_description("Remove LlandowEditor from this computer? Your projects and settings are kept.")
        .set_buttons(rfd::MessageButtons::YesNo)
        .show();
    if answer != rfd::MessageDialogResult::Yes {
        return Ok(());
    }
    // A running image cannot be deleted. Removing the rest would leave the
    // program on disk with no entry to remove it from.
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("Missing local application data folder.")?);
    if editor_open(&local.join(NAME).join("workspace")) {
        return Err("LlandowEditor is still open. Close every LlandowEditor window, then remove it again. Nothing has been removed.".into());
    }
    for link in [start_menu(), desktop()].into_iter().flatten() {
        let _ = fs::remove_file(link);
    }
    unregister();
    let dir = home.parent().ok_or("Missing installation folder.")?;
    // All but the running image can go now.
    for file in own_files(&home).iter().filter(|file| **file != home) {
        let _ = fs::remove_file(file);
    }
    remove_folder_after_exit(dir)
}

/// The files the editor itself puts in its folder: the program, the image an
/// update replaced and staged downloads. Anything else there is the user's.
fn own_files(home: &Path) -> Vec<PathBuf> {
    let mut files = vec![home.to_owned()];
    let previous = install::previous_path(home);
    let Some(entries) = home.parent().and_then(|dir| fs::read_dir(dir).ok()) else { return files };
    files.extend(entries.flatten().filter(|entry| entry.file_type().is_ok_and(|t| t.is_file())).map(|entry| entry.path()).filter(|path| {
        // `NamedTempFile` names a staged file ".tmp" and six letters or digits.
        let staged = path.file_name().and_then(|name| name.to_str()).and_then(|name| name.strip_prefix(".tmp"));
        *path == previous || staged.is_some_and(|rest| rest.len() == 6 && rest.bytes().all(|b| b.is_ascii_alphanumeric()))
    }));
    files
}

/// A running program cannot delete its own image. Hand it to the command
/// processor, which waits for this process to end, deletes the editor's files by
/// name and removes the folder only if that leaves it empty.
fn remove_folder_after_exit(dir: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let text = dir.to_str().filter(|t| !t.contains(['"', '&', '^', '%', '!', '<', '>', '|'])).ok_or_else(|| {
        format!("LlandowEditor is removed from the Start menu and Installed apps. Delete the folder {} to finish.", dir.display())
    })?;
    // Names listed from the folder are plain: the two fixed ones and staged files.
    let files: String = own_files(&dir.join("LlandowEditor.exe")).iter().map(|file| format!(" \"{}\"", file.display())).collect();
    let system = PathBuf::from(std::env::var_os("SystemRoot").ok_or("Missing Windows folder.")?).join("System32");
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new(system.join("cmd.exe"))
        .current_dir(&system)
        .raw_arg(format!("/d /c \"ping -n 4 127.0.0.1 >nul & del /f /q{files} & rmdir \"{text}\"\""))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(drop)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
