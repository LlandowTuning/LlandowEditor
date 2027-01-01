//! The safety rules of the library backup, each on folders of its own under
//! the system's temporary folder.

use super::*;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("lt-library-backup-{}-{}", std::process::id(), uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }

    fn path(&self, rel: &str) -> PathBuf {
        join_rel(&self.0, rel)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

const GOLF: &str = "Hughes/Golf GTI.ltproj";
const CLIENTS: &str = ".llandow-clients.json";

/// A small library: a project with a cache folder, a deleted project and the client list.
fn library(temp: &Temp) -> PathBuf {
    let lib = temp.path("library");
    write(&join_rel(&lib, &format!("{GOLF}/project.json")), "golf");
    write(&join_rel(&lib, &format!("{GOLF}/working/journal")), "journal lines");
    write(&join_rel(&lib, &format!("{GOLF}/.lteditor/cache.bin")), "made again when needed");
    write(&join_rel(&lib, "Deleted projects/Old.ltproj/project.json"), "old");
    write(&join_rel(&lib, CLIENTS), "clients");
    lib
}

/// Every file under `dir` with its bytes: as text while short, else as their
/// hash, so that a failed comparison can be read. A link is listed as one and
/// not followed.
fn tree(dir: &Path) -> BTreeMap<String, String> {
    fn bytes_of(path: &Path) -> String {
        let bytes = fs::read(path).unwrap();
        if bytes.len() <= 40 { String::from_utf8_lossy(&bytes).into_owned() } else { fsio::sha256_hex(&bytes) }
    }
    fn walk(dir: &Path, rel: &str, into: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            let child = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            match kind_of(&entry.path()).unwrap() {
                Kind::Dir => walk(&entry.path(), &child, into),
                Kind::File(_) => drop(into.insert(child, bytes_of(&entry.path()))),
                _ => drop(into.insert(child, "<link>".to_owned())),
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(dir, "", &mut found);
    found
}

fn back_up(library: &Path, backup: &Path) -> RunReport {
    run(&RunOptions { library, backup, expect_id: None, keep_days: None, allow_big_loss: false }, &Progress::default()).unwrap()
}

fn is_refused<T>(result: Result<T, Error>) -> bool {
    matches!(result, Err(Error::Refused(_)))
}

/// Make `link` a link to the folder `target` that needs no special right: a
/// junction on Windows, a symbolic link elsewhere.
fn link_folder(target: &Path, link: &Path) {
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    assert!(matches!(kind_of(link).unwrap(), Kind::Link));
}

#[test]
fn a_second_run_copies_nothing() {
    let temp = Temp::new();
    let lib = library(&temp);
    let backup = temp.path("backup");

    let first = back_up(&lib, &backup);
    assert!(first.good() && first.checked, "{first:?}");
    assert_eq!((first.projects, first.files, first.copied_files), (2, 4, 4));
    // The copy is the library as a plain folder tree, without the editor's cache.
    let mut expected = tree(&lib);
    expected.retain(|path, _| !path.contains(".lteditor"));
    assert_eq!(tree(&backup.join(CURRENT)), expected);

    let second = back_up(&lib, &backup);
    assert!(second.good(), "{second:?}");
    assert_eq!((second.files, second.copied_files, second.copied_bytes, second.to_history), (4, 0, 0, 0));
    assert_eq!(tree(&backup.join(CURRENT)), expected);
    assert!(!backup.join(HISTORY).exists());
    assert_eq!(fs::read_dir(backup.join(INCOMING)).unwrap().count(), 0);

    // A folder renamed only by case is the same folder on Windows: its copy stays where it is.
    if cfg!(windows) {
        fs::rename(lib.join("Hughes"), lib.join("hughes")).unwrap();
        let third = back_up(&lib, &backup);
        assert!(third.good(), "{third:?}");
        assert_eq!((third.files, third.copied_files, third.to_history), (4, 0, 0));
        assert!(!backup.join(HISTORY).exists());
        assert_eq!(fs::read(join_rel(&backup.join(CURRENT), &format!("{GOLF}/project.json"))).unwrap(), b"golf");
        assert!(check(&backup, &Progress::default()).unwrap().good());
    }
}

#[test]
fn clearing_history_removes_only_listed_files_and_only_in_a_folder_with_the_marker() {
    let temp = Temp::new();
    let lib = library(&temp);
    let backup = temp.path("backup");
    back_up(&lib, &backup);
    // A changed file and a deleted one: the copies of both go to history.
    write(&join_rel(&lib, &format!("{GOLF}/project.json")), "golf, changed");
    fs::remove_file(join_rel(&lib, CLIENTS)).unwrap();
    let second = back_up(&lib, &backup);
    assert_eq!((second.copied_files, second.to_history), (1, 2), "{second:?}");
    let run_dir = fs::read_dir(backup.join(HISTORY)).unwrap().next().unwrap().unwrap().path();
    assert_eq!(fs::read(join_rel(&run_dir, &format!("{GOLF}/project.json"))).unwrap(), b"golf");
    assert_eq!(fs::read(join_rel(&run_dir, CLIENTS)).unwrap(), b"clients");
    let current = tree(&backup.join(CURRENT));
    assert_eq!(current[&format!("{GOLF}/project.json")], "golf, changed");

    // What a person put there, and a listed path that now leads out of the backup through a link.
    write(&run_dir.join("mine.txt"), "keep me");
    write(&backup.join(HISTORY).join("My own folder/note.txt"), "keep me too");
    let outside = temp.path("outside/Hughes");
    fs::create_dir_all(outside.parent().unwrap()).unwrap();
    fs::rename(run_dir.join("Hughes"), &outside).unwrap();
    link_folder(&outside, &run_dir.join("Hughes"));

    let month_later = now_secs() + 31 * DAY;
    // Not old enough yet: nothing goes.
    let before = tree(&backup);
    assert_eq!(prune(&backup, 30, now_secs()).unwrap(), PruneReport::default());
    assert_eq!(tree(&backup), before);
    // Without the marker the folder is not this tool's: refused, and nothing goes.
    fs::rename(backup.join(MARKER), temp.path("marker aside")).unwrap();
    let unmarked = tree(&backup);
    assert!(is_refused(prune(&backup, 30, month_later)));
    assert_eq!(tree(&backup), unmarked);
    fs::rename(temp.path("marker aside"), backup.join(MARKER)).unwrap();

    let report = prune(&backup, 30, month_later).unwrap();
    assert_eq!((report.removed_files, report.runs_cleared), (1, 0), "{report:?}");
    assert!(!run_dir.join(CLIENTS).exists());
    assert_eq!(fs::read(run_dir.join("mine.txt")).unwrap(), b"keep me");
    assert_eq!(fs::read(backup.join(HISTORY).join("My own folder/note.txt")).unwrap(), b"keep me too");
    // The link was not followed: the file it leads to is still there.
    assert_eq!(fs::read(join_rel(&outside, "Golf GTI.ltproj/project.json")).unwrap(), b"golf");
    assert!(report.left_alone.iter().any(|line| line.contains("link")), "{report:?}");
    assert_eq!(tree(&backup.join(CURRENT)), current);

    // With the link gone and the folder back, the rest of the run is cleared; the person's file keeps the folder.
    // A junction is removed as a folder, a symbolic link as a file.
    if cfg!(windows) { fs::remove_dir(run_dir.join("Hughes")) } else { fs::remove_file(run_dir.join("Hughes")) }.unwrap();
    fs::rename(&outside, run_dir.join("Hughes")).unwrap();
    let report = prune(&backup, 30, month_later).unwrap();
    assert_eq!((report.removed_files, report.runs_cleared), (1, 0), "{report:?}");
    assert!(!run_dir.join("Hughes").exists());
    assert_eq!(fs::read(run_dir.join("mine.txt")).unwrap(), b"keep me");
    assert_eq!(tree(&backup.join(CURRENT)), current);
}

#[test]
fn a_backup_folder_in_the_library_or_one_that_is_not_a_backup_is_refused() {
    let temp = Temp::new();
    let lib = library(&temp);
    let before = tree(&lib);
    let try_run = |backup: &Path, expect_id: Option<&str>| {
        run(&RunOptions { library: &lib, backup, expect_id, keep_days: Some(30), allow_big_loss: false }, &Progress::default())
    };

    // The library itself, a new folder in it, a folder of it, and a folder that holds it.
    for place in [lib.clone(), lib.join("Backups"), lib.join("Hughes"), temp.0.clone()] {
        assert!(is_refused(try_run(&place, None)), "{}", place.display());
    }
    assert_eq!(tree(&lib), before);
    assert!(!lib.join("Backups").exists() && !temp.0.join(MARKER).exists());

    // A folder with someone's files and no marker is not made into a backup, and nothing else uses it as one.
    let documents = temp.path("documents");
    write(&documents.join("letter.txt"), "dear");
    write(&documents.join("history/2020-01-01T000000Z/old.txt"), "not ours");
    let untouched = tree(&documents);
    assert!(is_refused(try_run(&documents, None)));
    assert!(is_refused(check(&documents, &Progress::default())));
    assert!(is_refused(prune(&documents, 1, now_secs() + 10_000 * DAY)));
    assert!(is_refused(restore(&documents, &Selection::Everything, &Destination::NewFolder(temp.path("out")), &Progress::default())));
    assert!(is_refused(contents(&documents)));
    assert_eq!(tree(&documents), untouched);

    // Once a backup has been made, a run is tied to it: another backup, or a folder that is not there, is refused.
    let (first, other) = (temp.path("first"), temp.path("other"));
    let id = try_run(&first, None).unwrap().backup_id;
    try_run(&other, None).unwrap();
    assert!(try_run(&first, Some(&id)).unwrap().good());
    assert!(is_refused(try_run(&other, Some(&id))));
    assert!(is_refused(try_run(&temp.path("not connected"), Some(&id))));
    assert!(!temp.path("not connected").exists());
    // And to its projects folder: pointed at another one, it would take every project for deleted.
    let elsewhere = temp.path("another library");
    write(&elsewhere.join("Polo.ltproj/project.json"), "polo");
    let kept = tree(&first.join(CURRENT));
    let options = RunOptions { library: &elsewhere, backup: &first, expect_id: Some(&id), keep_days: Some(30), allow_big_loss: false };
    assert!(matches!(run(&options, &Progress::default()), Err(Error::Ask(_))));
    assert_eq!(tree(&first.join(CURRENT)), kept);
    assert!(!first.join(HISTORY).exists());
}

#[test]
fn restore_never_replaces_or_deletes_what_is_already_there() {
    let temp = Temp::new();
    let lib = library(&temp);
    let backup = temp.path("backup");
    back_up(&lib, &backup);
    // The library moves on after the backup.
    write(&join_rel(&lib, &format!("{GOLF}/project.json")), "golf, newer work");
    write(&join_rel(&lib, CLIENTS), "newer clients");
    let before = tree(&lib);
    let restored = |after: &BTreeMap<String, String>, start: &str, end: &str| -> Vec<String> {
        after.iter().filter(|(path, _)| path.starts_with(start) && path.ends_with(end)).map(|(_, text)| text.clone()).collect()
    };

    let into_library = Destination::Library(lib.clone());
    let report = restore(&backup, &Selection::Everything, &into_library, &Progress::default()).unwrap();
    assert!(report.damaged.is_empty() && report.problems.is_empty(), "{report:?}");
    assert_eq!((report.restored.len(), report.kept_beside.len(), report.files), (2, 3, 4));
    let after = tree(&lib);
    for (path, bytes) in &before {
        assert_eq!(after.get(path), Some(bytes), "{path} was changed by the restore");
    }
    // The restored copies stand beside what was there, under names of their own.
    assert_eq!(restored(&after, "Hughes/Golf GTI (restored ", ").ltproj/project.json"), ["golf"]);
    assert_eq!(restored(&after, ".llandow-clients (restored ", ").json"), ["clients"]);
    assert_eq!(after.len(), before.len() + 4);

    // A second restore takes yet another name: the first restored copy is not replaced either.
    let chosen = Selection::Projects(vec![GOLF.to_owned()]);
    restore(&backup, &chosen, &into_library, &Progress::default()).unwrap();
    let again = tree(&lib);
    for (path, bytes) in &after {
        assert_eq!(again.get(path), Some(bytes), "{path} was changed by the second restore");
    }
    assert_eq!(restored(&again, "Hughes/Golf GTI (restored ", "/project.json").len(), 2);
    assert!(again.keys().all(|path| !path.contains(".restoring-")));

    // A new folder must be empty: one with files in it is refused and left as it is.
    let full = temp.path("full");
    write(&full.join("mine.txt"), "mine");
    assert!(is_refused(restore(&backup, &Selection::Everything, &Destination::NewFolder(full.clone()), &Progress::default())));
    assert_eq!(tree(&full).into_keys().collect::<Vec<_>>(), ["mine.txt"]);

    // A file that is damaged in the backup is named and left out, not restored as if it were good.
    fs::write(join_rel(&backup.join(CURRENT), "Deleted projects/Old.ltproj/project.json"), "odd").unwrap();
    let fresh = temp.path("fresh");
    let report = restore(&backup, &Selection::Everything, &Destination::NewFolder(fresh.clone()), &Progress::default()).unwrap();
    assert_eq!(report.damaged, ["Deleted projects/Old.ltproj/project.json"]);
    let files: Vec<String> = tree(&fresh).into_keys().collect();
    assert_eq!(files, [CLIENTS.to_owned(), format!("{GOLF}/project.json"), format!("{GOLF}/working/journal")]);
    assert_eq!(fs::read(join_rel(&fresh, &format!("{GOLF}/project.json"))).unwrap(), b"golf");
}

#[test]
fn the_check_finds_a_damaged_and_a_missing_file_and_the_next_run_copies_them_again() {
    let temp = Temp::new();
    let lib = library(&temp);
    let backup = temp.path("backup");
    back_up(&lib, &backup);
    let good = check(&backup, &Progress::default()).unwrap();
    assert!(good.good(), "{good:?}");
    assert_eq!((good.files, good.projects), (4, 2));
    assert_eq!(contents(&backup).unwrap().last_check.map(|c| (c.files, c.damaged, c.missing)), Some((4, 0, 0)));

    // The same length and other bytes: only reading the file can tell.
    let project_json = format!("{GOLF}/project.json");
    fs::write(join_rel(&backup.join(CURRENT), &project_json), "gulf").unwrap();
    fs::remove_file(join_rel(&backup.join(CURRENT), CLIENTS)).unwrap();
    let report = check(&backup, &Progress::default()).unwrap();
    assert!(!report.good());
    assert_eq!(report.damaged, [project_json.as_str()]);
    assert_eq!(report.missing, [CLIENTS]);

    // The next run copies both again. The damaged copy is kept in history, not thrown away.
    let again = back_up(&lib, &backup);
    assert_eq!((again.copied_files, again.to_history), (2, 1), "{again:?}");
    assert_eq!(fs::read(join_rel(&backup.join(CURRENT), &project_json)).unwrap(), b"golf");
    assert!(check(&backup, &Progress::default()).unwrap().good());
}

#[test]
fn a_folder_that_vanishes_while_the_projects_folder_is_listed_is_not_taken_as_deleted() {
    let temp = Temp::new();
    let lib = library(&temp);
    let backup = temp.path("backup");
    back_up(&lib, &backup);
    let kept = tree(&backup.join(CURRENT));

    // As a disk that drops out: the name was listed, and then it is not there.
    let (from, aside) = (lib.join("Hughes"), temp.path("aside"));
    run::AFTER_ROOT_LISTING.with(|hook| *hook.borrow_mut() = Some(Box::new(move || fs::rename(&from, &aside).unwrap())));
    let report = back_up(&lib, &backup);
    assert!(!report.good(), "{report:?}");
    assert!(report.problems.iter().any(|line| line.contains("Hughes") && line.contains("could not be found")), "{report:?}");
    assert_eq!(report.to_history, 0);
    assert_eq!(tree(&backup.join(CURRENT)), kept);
    assert!(!backup.join(HISTORY).exists());

    // A run that lists the folder without it takes the project as deleted: its copy goes to history.
    let next = back_up(&lib, &backup);
    assert!(next.good(), "{next:?}");
    assert_eq!((next.to_history, next.files), (2, 2));
}

#[test]
fn carrying_on_a_backup_from_another_or_an_emptied_projects_folder_asks_first() {
    let temp = Temp::new();
    let lib = library(&temp);
    let backup = temp.path("backup");
    back_up(&lib, &backup);
    let kept = tree(&backup.join(CURRENT));
    let try_run = |library: &Path, allow_big_loss: bool| {
        run(&RunOptions { library, backup: &backup, expect_id: None, keep_days: Some(30), allow_big_loss }, &Progress::default())
    };

    // A new computer with one new project, and the old backup folder chosen again.
    let fresh = temp.path("new library");
    write(&fresh.join("Polo.ltproj/project.json"), "polo");
    assert!(matches!(try_run(&fresh, false), Err(Error::Ask(_))));
    // The same projects folder with most of it gone.
    fs::remove_dir_all(lib.join("Hughes")).unwrap();
    fs::remove_file(join_rel(&lib, CLIENTS)).unwrap();
    assert!(matches!(try_run(&lib, false), Err(Error::Ask(_))));
    assert_eq!(tree(&backup.join(CURRENT)), kept);
    assert!(!backup.join(HISTORY).exists());

    // Only when the user has said that it is meant.
    let report = try_run(&lib, true).unwrap();
    assert!(report.good(), "{report:?}");
    assert_eq!((report.to_history, report.files), (3, 1));
}
