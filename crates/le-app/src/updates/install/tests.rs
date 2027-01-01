use super::*;
use std::os::windows::fs::OpenOptionsExt;
use std::time::Duration;

/// Never reached, however busy the computer is.
const LONG: Duration = Duration::from_secs(120);

fn real_link(target: &Path, previous: &Path) -> io::Result<()> {
    fs::hard_link(target, previous)
}

/// As a file system without second names answers.
fn no_link(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(1))
}

/// The link with the rename, and the fallback.
const WAYS: [fn(&Path, &Path) -> io::Result<()>; 2] = [real_link, no_link];

fn read_only(path: &Path) {
    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(path, permissions).unwrap();
}

/// A new editor, downloaded beside the installed one.
fn staged(dir: &Path) -> TempPath {
    let file = NamedTempFile::new_in(dir).unwrap().into_temp_path();
    fs::write(&file, "new").unwrap();
    file
}

#[test]
fn failed_publish_restores_the_original_and_an_occupied_previous_file_is_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("portable.exe");
    fs::write(&target, "old").unwrap();
    let missing = NamedTempFile::new_in(dir.path()).unwrap().into_temp_path();
    fs::remove_file(&missing).unwrap();
    assert!(replace(missing, &target).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), "old");
    fs::write(previous_path(&target), "other").unwrap();
    let stage = NamedTempFile::new_in(dir.path()).unwrap().into_temp_path();
    assert_eq!(
        replace(stage, &target).unwrap_err().to_string(),
        "Another Llandow Editor window from before the last update is still open. Close it, then start the editor again."
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), "old");
    assert_eq!(fs::read_to_string(previous_path(&target)).unwrap(), "other");
}

#[test]
fn a_new_editor_that_stays_held_leaves_the_old_one_installed() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("portable.exe");
    for link in WAYS {
        fs::write(&exe, "old").unwrap();
        let next = staged(dir.path());
        let scanner = fs::File::options().read(true).share_mode(1).open(&next).unwrap();
        let error = replace_with(next, &exe, Duration::from_millis(500), link).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(32), "{error}");
        assert_eq!(fs::read(&exe).unwrap(), b"old");
        assert!(!previous_path(&exe).exists());
        drop(scanner);
    }
}

#[test]
fn a_new_editor_open_for_reading_and_a_read_only_installed_one_do_not_stop_the_update() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("portable.exe");
    for link in WAYS {
        // A virus scanner has the new file open and shares everything.
        fs::write(&exe, "old").unwrap();
        let next = staged(dir.path());
        let scanner = fs::File::options().read(true).share_mode(7).open(&next).unwrap();
        replace_with(next, &exe, LONG, link).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        drop(scanner);
        // The installed program was marked read-only.
        fs::write(&exe, "old").unwrap();
        read_only(&exe);
        replace_with(staged(dir.path()), &exe, LONG, link).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        assert!(!previous_path(&exe).exists(), "the next update would find an earlier image in its way");
    }
}

#[test]
fn a_held_installed_editor_is_waited_for_and_otherwise_left_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("portable.exe");
    for link in WAYS {
        fs::write(&exe, "old").unwrap();
        let lock = fs::File::options().read(true).share_mode(1).open(&exe).unwrap();
        let error = replace_with(staged(dir.path()), &exe, Duration::from_millis(500), link).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(32), "{error}");
        assert_eq!(fs::read(&exe).unwrap(), b"old");
        assert!(!previous_path(&exe).exists());
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            drop(lock);
        });
        replace_with(staged(dir.path()), &exe, LONG, link).unwrap();
        release.join().unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
    }
}

#[test]
fn replaces_a_running_windows_image_without_closing_it() {
    for link in WAYS {
        let dir = tempfile::tempdir().unwrap();
        let running = Running::start(dir.path());
        let exe = dir.path().join("portable.exe");
        replace_with(staged(dir.path()), &exe, LONG, link).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        // Windows keeps a running image. The new editor removes it at its next start.
        assert!(previous_path(&exe).exists());
        running.stop();
        clear_previous(&exe);
        assert!(!previous_path(&exe).exists());
        assert_eq!(fs::read(&exe).unwrap(), b"new");
    }
}

#[test]
#[ignore = "child process for replaces_a_running_windows_image_without_closing_it"]
fn tests_wait_for_replace() {
    if !Path::new("portable.exe").exists() {
        return;
    }
    fs::write("started", []).unwrap();
    let done = Path::new("done");
    for _ in 0..6000 {
        if done.exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("Update did not complete");
}

#[test]
fn a_running_editor_removes_the_second_name_a_stopped_update_gave_it() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::start(dir.path());
    let exe = dir.path().join("portable.exe");
    fs::hard_link(&exe, previous_path(&exe)).unwrap();
    clear_previous(&exe);
    assert!(exe.exists() && !previous_path(&exe).exists());
    running.stop();
}

#[test]
fn an_earlier_image_is_only_removed_beside_an_installed_editor() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("portable.exe");
    let previous = previous_path(&exe);
    let image = "MZ-LlandowEditor-release:1.0.0:";
    // Stopped after the old editor was moved aside: the only copy there is.
    fs::write(&previous, image).unwrap();
    clear_previous(&exe);
    assert_eq!(fs::read_to_string(&previous).unwrap(), image);
    // A leftover of a completed update, read-only as the editor was, does not stop the next one.
    fs::write(&exe, "old").unwrap();
    read_only(&previous);
    replace_with(staged(dir.path()), &exe, LONG, real_link).unwrap();
    assert_eq!(fs::read(&exe).unwrap(), b"new");
    assert!(!previous.exists());
}

#[test]
fn an_editor_that_starts_meanwhile_and_clears_the_second_name_does_not_stop_the_update() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::start(dir.path());
    let exe = dir.path().join("portable.exe");
    let calls = std::cell::Cell::new(0);
    let cleared = |target: &Path, previous: &Path| {
        fs::hard_link(target, previous)?;
        calls.set(calls.get() + 1);
        if calls.get() == 1 { fs::remove_file(previous) } else { Ok(()) }
    };
    replace_with(staged(dir.path()), &exe, LONG, cleared).unwrap();
    assert_eq!(calls.get(), 2);
    assert_eq!(fs::read(&exe).unwrap(), b"new");
    running.stop();
}

#[test]
fn when_the_old_editor_cannot_be_put_back_the_new_one_is_installed_or_kept() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("portable.exe");
    let previous = previous_path(&exe);
    let why = io::Error::other("The first reason.");
    let moment = Duration::from_millis(300);
    fs::write(&previous, "old").unwrap();
    let lock = |path: &Path| fs::File::options().read(true).share_mode(1).open(path).unwrap();

    // Neither can be moved: both stay, and the error names them.
    let next = staged(dir.path());
    let at = next.to_path_buf();
    let holders = (lock(&previous), lock(&next));
    let error = put_back(next, &previous, &exe, &why, moment).unwrap_err().to_string();
    assert!(error.contains("The first reason."), "{error}");
    for path in [&at, &previous, &exe] {
        assert!(error.contains(&path.display().to_string()), "{error}");
    }
    assert!(!exe.exists());
    assert_eq!(fs::read(&at).unwrap(), b"new");
    assert_eq!(fs::read(&previous).unwrap(), b"old");

    // Only the old one is held: the new one takes the installed name.
    drop(holders.1);
    assert!(put_back(TempPath::try_from_path(&at).unwrap(), &previous, &exe, &why, moment).unwrap().is_none());
    assert_eq!(fs::read(&exe).unwrap(), b"new");
    drop(holders.0);

    // Nothing is held: the old one is back and the new one can be tried again.
    fs::remove_file(&exe).unwrap();
    let again = put_back(staged(dir.path()), &previous, &exe, &why, moment).unwrap().unwrap();
    assert_eq!(fs::read(&again).unwrap(), b"new");
    assert_eq!(fs::read(&exe).unwrap(), b"old");
}

/// A copy of this test program that runs from `portable.exe` in `dir` until
/// [`Running::stop`].
struct Running {
    child: std::process::Child,
    dir: PathBuf,
}

impl Running {
    fn start(dir: &Path) -> Self {
        let exe = dir.join("portable.exe");
        fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let mut child = std::process::Command::new(&exe)
            .args(["--exact", "updates::install::tests::tests_wait_for_replace", "--ignored"])
            .current_dir(dir)
            .spawn()
            .unwrap();
        // On a busy machine the child can take seconds to reach its test body. Go on only
        // once it is demonstrably running from the image, and give it ample time afterwards.
        let started = dir.join("started");
        for _ in 0..3000 {
            if started.exists() || child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(started.exists(), "the child never started");
        Self { child, dir: dir.to_owned() }
    }

    fn stop(mut self) {
        assert!(self.child.try_wait().unwrap().is_none(), "the running editor was closed");
        fs::write(self.dir.join("done"), []).unwrap();
        assert!(self.child.wait().unwrap().success());
    }
}

#[test]
fn a_running_editor_is_replaced_after_a_stop_that_left_only_the_second_name() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::start(dir.path());
    let exe = dir.path().join("portable.exe");
    fs::hard_link(&exe, previous_path(&exe)).unwrap();
    replace(staged(dir.path()), &exe).unwrap();
    assert_eq!(fs::read(&exe).unwrap(), b"new");
    running.stop();
}

#[test]
fn a_new_editor_a_scanner_holds_for_some_seconds_is_waited_for() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("portable.exe");
    fs::write(&exe, "old").unwrap();
    let next = staged(dir.path());
    let scanner = fs::File::options().read(true).share_mode(1).open(&next).unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        drop(scanner);
    });
    replace_with(next, &exe, LONG, real_link).unwrap();
    release.join().unwrap();
    assert_eq!(fs::read(&exe).unwrap(), b"new");
}

#[test]
fn the_installed_name_is_never_empty_while_the_editor_is_replaced() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("portable.exe");
    fs::write(&exe, "old").unwrap();
    let done = std::sync::Arc::new(AtomicBool::new(false));
    let (path, stop) = (exe.clone(), done.clone());
    let watcher = std::thread::spawn(move || {
        let mut missing = 0;
        while !stop.load(Ordering::Relaxed) {
            missing += usize::from(fs::metadata(&path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound));
        }
        missing
    });
    for _ in 0..30 {
        replace(staged(dir.path()), &exe).unwrap();
    }
    done.store(true, Ordering::Relaxed);
    assert_eq!(watcher.join().unwrap(), 0, "the installed editor was missing for a moment");
}
