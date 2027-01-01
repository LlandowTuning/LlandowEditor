use super::*;

#[test]
fn a_first_run_installs_the_editor_and_a_newer_installed_one_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let download = dir.path().join("LlandowEditorSetup.exe");
    let mine = format!("MZ-LlandowEditor-release:{}:", crate::BUILD);
    fs::write(&download, &mine).unwrap();
    let home = dir.path().join("Programs").join(NAME).join("LlandowEditor.exe");
    assert!(!keeps_installed(&home));
    fs::create_dir_all(home.parent().unwrap()).unwrap();
    // An older installed editor is replaced, and no previous image is left behind.
    fs::write(&home, "MZ-LlandowEditor-release:{}:LlandowEditor-release:0.0.1:").unwrap();
    assert!(!keeps_installed(&home));
    assert_eq!(install::release_of(&home).as_deref(), Some("0.0.1"));
    let stage = tempfile::NamedTempFile::new_in(home.parent().unwrap()).unwrap();
    fs::write(stage.path(), &mine).unwrap();
    install::replace(stage.into_temp_path(), &home).unwrap();
    assert_eq!(fs::read_to_string(&home).unwrap(), mine);
    assert!(!install::previous_path(&home).exists());
    assert!(keeps_installed(&home));
    fs::write(&home, "MZ-LlandowEditor-release:999.0.0:").unwrap();
    assert!(keeps_installed(&home));
}

#[test]
fn only_a_downloaded_editor_image_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("LlandowEditor.exe");
    fs::write(&home, "MZ-LlandowEditor-release:1.0.0:").unwrap();
    let other = dir.path().join("notes.exe");
    fs::write(&other, "not an editor").unwrap();
    let text = dir.path().join("editor.txt");
    fs::write(&text, "MZ-LlandowEditor-release:1.0.0:").unwrap();
    let download = dir.path().join("LlandowEditorSetup.exe");
    fs::write(&download, "MZ-LlandowEditor-release:1.0.0:").unwrap();
    // Kept where it is, as on a stick that installs several computers.
    let kept = tempfile::tempdir().unwrap();
    let stick = kept.path().join("LlandowEditorSetup.exe");
    fs::write(&stick, "MZ-LlandowEditor-release:1.0.0:").unwrap();
    for path in [&home, &other, &text, &download, &stick] {
        remove_source(path, &home, Some(dir.path()), None);
    }
    assert!(home.exists() && other.exists() && text.exists() && stick.exists());
    assert!(!download.exists());
}

#[test]
fn the_folder_is_only_handed_to_the_command_processor_when_its_name_is_plain() {
    let error = remove_folder_after_exit(Path::new(r"D:\apps\a&b\LlandowEditor")).unwrap_err();
    assert!(error.contains("Delete the folder"));
}

#[test]
fn removing_the_editor_leaves_the_users_own_files_in_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join(NAME);
    fs::create_dir(&folder).unwrap();
    let exe = folder.join("LlandowEditor.exe");
    let own = [exe.clone(), install::previous_path(&exe), folder.join(".tmpAb12Cd")];
    let theirs = [folder.join("notes.txt"), folder.join("Car.ltproj").join("project.json")];
    fs::create_dir(folder.join("Car.ltproj")).unwrap();
    for file in own.iter().chain(&theirs) {
        fs::write(file, "x").unwrap();
    }
    remove_folder_after_exit(&folder).unwrap();
    wait_for(|| own.iter().all(|file| !file.exists()));
    // The command processor still has its last step to run.
    std::thread::sleep(Duration::from_secs(1));
    assert!(theirs.iter().all(|file| file.exists()), "a file of the user's was removed");
}

#[test]
fn removing_the_editor_takes_its_folder_when_nothing_else_is_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join(NAME);
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("LlandowEditor.exe"), "x").unwrap();
    remove_folder_after_exit(&folder).unwrap();
    wait_for(|| !folder.exists());
}

/// Removal happens in another process, a few seconds later.
fn wait_for(done: impl Fn() -> bool) {
    let until = std::time::Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(std::time::Instant::now() < until, "the editor's files were not removed");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Reads a shortcut back, as the shell would.
fn working_directory(link: &Path) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{Interface, PCWSTR};
    let file = wide(link.as_os_str());
    let mut folder = [0u16; 1024];
    // SAFETY: COM is initialised and released on this thread around the calls,
    // and both buffers outlive them.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        {
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            shell.cast::<IPersistFile>().unwrap().Load(PCWSTR(file.as_ptr()), STGM_READ).unwrap();
            shell.GetWorkingDirectory(&mut folder).unwrap();
        }
        CoUninitialize();
    }
    let end = folder.iter().position(|&c| c == 0).unwrap();
    PathBuf::from(std::ffi::OsString::from_wide(&folder[..end]))
}

#[test]
fn a_shortcut_does_not_start_the_editor_in_its_own_folder() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join(NAME).join("LlandowEditor.exe");
    fs::create_dir(home.parent().unwrap()).unwrap();
    fs::write(&home, "x").unwrap();
    let link = dir.path().join("LlandowEditor.lnk");
    shortcut(&home, &link).unwrap();
    let folder = working_directory(&link);
    assert!(!same(&folder, home.parent().unwrap()), "{}", folder.display());
    assert!(folder.is_dir(), "{}", folder.display());
}

#[test]
fn removal_names_only_the_files_the_editor_put_there() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("LlandowEditor.exe");
    let own = [exe.clone(), install::previous_path(&exe), dir.path().join(".tmpAb12Cd")];
    for file in own.iter().chain(&[dir.path().join("notes.txt"), dir.path().join(".tmpnotes.txt")]) {
        fs::write(file, "x").unwrap();
    }
    let mut named = own_files(&exe);
    named.sort();
    let mut own = own.to_vec();
    own.sort();
    assert_eq!(named, own);
}

#[test]
fn an_open_editor_holds_back_its_removal() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    assert!(!editor_open(&workspace));
    let profile = workspace.join("0123");
    fs::create_dir_all(&profile).unwrap();
    let lock = fs::File::create(profile.join("desktop.lock")).unwrap();
    assert!(!editor_open(&workspace), "a lock file that nobody holds is left over");
    lock.try_lock().unwrap();
    assert!(editor_open(&workspace));
    drop(lock);
    assert!(!editor_open(&workspace));
}

#[test]
fn the_download_that_installed_the_editor_is_not_passed_on_to_later_starts() {
    // SAFETY: Windows allows changing the environment while other threads run.
    unsafe { std::env::set_var(SOURCE, r"C:\Downloads\LlandowEditorSetup.exe") };
    assert_eq!(take_source(), Some(PathBuf::from(r"C:\Downloads\LlandowEditorSetup.exe")));
    assert_eq!(std::env::var_os(SOURCE), None);
    assert_eq!(take_source(), None);
}

#[test]
fn only_a_download_in_downloads_or_on_the_desktop_is_deleted() {
    let downloads = Path::new(r"C:\People\ann\Downloads");
    let desktop = Path::new(r"C:\People\ann\Desktop");
    let may = |source: &str| may_delete(Path::new(source), Some(downloads), Some(desktop));
    for inside in [
        r"C:\People\ann\Downloads\LlandowEditor.exe",
        r"C:\People\ann\Downloads\new\LlandowEditor.exe",
        r"c:\people\ANN\downloads\LlandowEditor.exe",
        r"C:\People\ann\Desktop\LlandowEditor.exe",
    ] {
        assert!(may(inside), "{inside}");
    }
    for elsewhere in [
        r"\\server\share\LlandowEditor.exe",
        r"E:\People\ann\Downloads\LlandowEditor.exe",
        r"C:\People\ann\Downloads2\LlandowEditor.exe",
        r"C:\People\ann\LlandowEditor.exe",
        r"C:\People\ann\Downloads\..\LlandowEditor.exe",
        r"C:\People\ann\Downloads",
    ] {
        assert!(!may(elsewhere), "{elsewhere}");
    }
    assert!(!may_delete(Path::new(r"C:\People\ann\Downloads\LlandowEditor.exe"), None, None));
}

#[test]
fn a_download_run_while_the_editor_is_open_says_so_and_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let downloads = dir.path().join("Downloads");
    fs::create_dir(&downloads).unwrap();
    let home = dir.path().join("LlandowEditor.exe");
    let download = downloads.join("LlandowEditorSetup.exe");
    for file in [&home, &download] {
        fs::write(file, "MZ-LlandowEditor-release:1.0.0:").unwrap();
    }
    let told = |source: Option<PathBuf>, running: &Path| installed_while_open(source, running, &home, Some(&downloads), None);
    // An ordinary second start, and a copy that is not the installed editor.
    assert_eq!(told(None, &home), None);
    assert_eq!(told(Some(download.clone()), &dir.path().join("other.exe")), None);
    assert!(download.exists());
    let notice = told(Some(download.clone()), &home).expect("the user is told");
    assert!(notice.contains(crate::BUILD) && notice.contains("opened"), "{notice}");
    assert!(!download.exists() && home.exists());
}

#[test]
fn a_first_install_waits_for_a_scanner_that_holds_the_new_editor() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("LlandowEditor.exe");
    let stage = tempfile::NamedTempFile::new_in(dir.path()).unwrap().into_temp_path();
    fs::write(&stage, "new").unwrap();
    let scanner = fs::File::options().read(true).share_mode(1).open(&stage).unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        drop(scanner);
    });
    publish(stage, &home).unwrap();
    release.join().unwrap();
    assert_eq!(fs::read(&home).unwrap(), b"new");
}
