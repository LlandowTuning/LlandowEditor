//! Every test works in a folder of its own under the temp folder.
use super::*;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("lt-deleted-{}-{}", std::process::id(), new_id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }

    /// The projects folder. Its neighbours stand for the rest of the disk.
    fn library(&self) -> PathBuf {
        let root = self.0.join("library");
        fs::create_dir_all(&root).unwrap();
        root
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn delete(root: &Path, folder: &str, name: &str, value: u8) -> String {
    let p = root.join(folder);
    drop(Project::create(&p, name, vec![value; 4096]).unwrap());
    let moved = delete_project(&p, root).unwrap();
    moved.file_name().unwrap().to_str().unwrap().to_string()
}

/// Give a deleted project another time of deletion.
fn redate(root: &Path, folder: &str, stamp: &str) -> String {
    let bin = root.join(DELETED_DIR);
    let new = format!("{}{SUFFIX}{stamp}", parse(folder).unwrap().0);
    fs::rename(bin.join(folder), bin.join(&new)).unwrap();
    new
}

/// A link to a folder: a junction on Windows, which needs no special rights.
fn link_dir(link: &Path, target: &Path) {
    #[cfg(windows)]
    {
        let done = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

const OLD: &str = "20200102T030405Z";

#[test]
fn only_names_delete_project_makes_are_recognised() {
    assert_eq!(parse("Golf.ltproj.deleted-19700102T000001Z"), Some(("Golf.ltproj", DAY + 1)));
    assert_eq!(parse("Golf.ltproj.deleted-20000229T000000Z-12"), Some(("Golf.ltproj", 951_782_400)));
    assert_eq!(parse("a.ltproj.deleted-x.LTPROJ.deleted-20261209T130405Z"), Some(("a.ltproj.deleted-x.LTPROJ", 1_796_821_445)));
    for bad in [
        "",
        ".",
        "..",
        "Golf.ltproj",
        "Golf.deleted-20000229T000000Z",
        ".ltproj.deleted-20000229T000000Z",
        "Golf.ltproj.deleted-",
        "Golf.ltproj.deleted-20010229T000000Z",
        "Golf.ltproj.deleted-20001301T000000Z",
        "Golf.ltproj.deleted-20000000T000000Z",
        "Golf.ltproj.deleted-20000229T240000Z",
        "Golf.ltproj.deleted-20000229T000000Z-",
        "Golf.ltproj.deleted-20000229T000000Z-a",
        "Golf.ltproj.deleted-20000229T000000Z.bak",
        "Golf.ltproj.deleted-2000022éT00000Z",
        "../Golf.ltproj.deleted-20000229T000000Z",
        "..\\Golf.ltproj.deleted-20000229T000000Z",
        "C:Golf.ltproj.deleted-20000229T000000Z",
    ] {
        assert_eq!(parse(bad), None, "{bad}");
    }
    // What delete_project writes now is read back.
    let stamp = now_utc().replace([':', '-'], "");
    assert_eq!(fsio::format_utc(parse_stamp(&stamp).unwrap()).replace([':', '-'], ""), stamp);
}

#[test]
fn the_list_holds_deleted_projects_only_the_last_deleted_first() {
    let t = Temp::new();
    let root = t.library();
    assert_eq!(list(&root).unwrap(), []);
    let golf = delete(&root, "Golf.ltproj", "Golf GTD", 1);
    let volvo = delete(&root, "Volvo.ltproj", "Volvo", 2);
    let golf = redate(&root, &golf, OLD);
    let bin = root.join(DELETED_DIR);
    fs::create_dir(bin.join("My own folder")).unwrap();
    fs::create_dir(bin.join("Kept.ltproj")).unwrap();
    fs::write(bin.join("File.ltproj.deleted-20200102T030405Z"), b"a file").unwrap();
    // One that can no longer be read still shows, under its former folder name.
    fs::create_dir(bin.join("Broken.ltproj.deleted-20190102T030405Z")).unwrap();
    let found = list(&root).unwrap();
    assert_eq!(found.iter().map(|d| d.folder.as_str()).collect::<Vec<_>>(), [&volvo, &golf, "Broken.ltproj.deleted-20190102T030405Z"]);
    assert_eq!(found.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Volvo", "Golf GTD", "Broken"]);
    assert_eq!(found[1].deleted_text(), "2020-01-02 03:04");
    assert!(found[0].size.unwrap() >= 4096 && found[0].restorable && found[0].problem.is_none());
    assert!(!found[2].restorable);
    assert!(restore(&root, &found[2].folder).is_err());
}

#[test]
fn age_counts_whole_days_and_leaves_the_boundary() {
    let d =
        DeletedProject { folder: String::new(), name: String::new(), deleted_at: 1_000_000, size: None, restorable: true, problem: None };
    let month = 1_000_000 + 30 * DAY;
    assert!(!d.older_than(30, month));
    assert!(d.older_than(30, month + 1));
    assert!(!d.older_than(30, 0), "a clock set back");
    assert!(!d.older_than(u32::MAX, month));
}

#[test]
fn restore_numbers_a_taken_name_and_overwrites_nothing() {
    let t = Temp::new();
    let root = t.library();
    let first = delete(&root, "Golf.ltproj", "Golf", 1);
    let first = redate(&root, &first, OLD);
    let second = delete(&root, "Golf.ltproj", "Golf", 2);
    let second = redate(&root, &second, "20200102T030406Z");
    let third = delete(&root, "Golf.ltproj", "Golf", 3);
    assert_eq!(restore(&root, &first).unwrap(), root.join("Golf.ltproj"));
    assert_eq!(restore(&root, &second).unwrap(), root.join("Golf (2).ltproj"));
    // An empty folder and a file take a name as well.
    fs::create_dir(root.join("Golf (3).ltproj")).unwrap();
    fs::write(root.join("Golf (4).ltproj"), b"mine").unwrap();
    assert_eq!(restore(&root, &third).unwrap(), root.join("Golf (5).ltproj"));
    for (folder, value) in [("Golf.ltproj", 1), ("Golf (2).ltproj", 2), ("Golf (5).ltproj", 3)] {
        assert_eq!(Project::open(&root.join(folder)).unwrap().working(0).unwrap()[0], value);
    }
    assert_eq!(fs::read(root.join("Golf (4).ltproj")).unwrap(), b"mine");
    assert_eq!(list(&root).unwrap(), []);
    assert!(restore(&root, &first).is_err(), "it is no longer there");
}

#[test]
fn remove_takes_one_folder_with_its_read_only_files() {
    let t = Temp::new();
    let root = t.library();
    let golf = delete(&root, "Golf.ltproj", "Golf", 1);
    let volvo = delete(&root, "Volvo.ltproj", "Volvo", 2);
    let live = root.join("Live.ltproj");
    drop(Project::create(&live, "Live", vec![3; 4096]).unwrap());
    let locked = root.join(DELETED_DIR).join(&golf).join("elements/read-only.txt");
    fs::write(&locked, b"x").unwrap();
    let mut permissions = fs::metadata(&locked).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&locked, permissions).unwrap();
    remove(&root, &golf).unwrap();
    assert_eq!(list(&root).unwrap().iter().map(|d| d.folder.as_str()).collect::<Vec<_>>(), [&volvo]);
    assert!(live.join(MANIFEST).is_file());
    assert!(remove(&root, &golf).is_err());
}

#[test]
fn nothing_outside_the_folder_can_be_named() {
    let t = Temp::new();
    let root = t.library();
    let golf = delete(&root, "Golf.ltproj", "Golf", 1);
    let bin = root.join(DELETED_DIR);
    // The same name in the library itself, and one level deeper.
    fs::create_dir(root.join(&golf)).unwrap();
    fs::create_dir_all(bin.join("mine").join(&golf)).unwrap();
    fs::create_dir(bin.join("Kept.ltproj")).unwrap();
    fs::write(root.join("Outside.txt"), b"keep").unwrap();
    let absolute = root.join(&golf).display().to_string();
    for name in ["", ".", "..", "Kept.ltproj", "mine", "../Outside.txt", &format!("../{golf}"), &format!("mine/{golf}"), &absolute] {
        assert!(remove(&root, name).is_err(), "{name}");
        assert!(restore(&root, name).is_err(), "{name}");
    }
    assert!(root.join(&golf).is_dir() && bin.join("mine").join(&golf).is_dir() && bin.join("Kept.ltproj").is_dir());
    assert!(root.join("Outside.txt").is_file() && bin.join(&golf).join(MANIFEST).is_file());
}

#[test]
fn links_are_refused_wherever_they_are() {
    let t = Temp::new();
    let root = t.library();
    let outside = t.0.join("outside.ltproj");
    drop(Project::create(&outside, "Outside", vec![9; 4096]).unwrap());
    let golf = delete(&root, "Golf.ltproj", "Golf", 1);
    let bin = root.join(DELETED_DIR);
    // A link named like a deleted project is not one.
    let linked = format!("Linked.ltproj{SUFFIX}{OLD}");
    link_dir(&bin.join(&linked), &outside);
    assert_eq!(list(&root).unwrap().len(), 1);
    assert!(remove(&root, &linked).is_err());
    assert!(restore(&root, &linked).is_err());
    // A link inside a deleted project keeps all of it in place.
    link_dir(&bin.join(&golf).join("away"), &outside);
    let found = list(&root).unwrap();
    assert!(found[0].size.is_none() && found[0].problem.as_deref().unwrap().contains("link"), "{found:?}");
    assert!(remove(&root, &golf).is_err());
    assert!(bin.join(&golf).join(MANIFEST).is_file(), "nothing was removed");
    // Deleted projects itself may not be a link.
    let other = t.0.join("other");
    fs::create_dir(&other).unwrap();
    link_dir(&other.join(DELETED_DIR), &bin);
    assert!(list(&other).is_err());
    assert!(remove(&other, &golf).is_err() && restore(&other, &golf).is_err());
    assert_eq!(Project::open(&outside).unwrap().working(0).unwrap()[0], 9);
}
