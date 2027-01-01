//! Import a complete WinOLS project from a direct project selection.
use super::{Rights, folder};
use le_core::project::{EXTENSION, folder_name, fsio};
use le_services::{
    Services,
    project_import::{Format, Input, NativeSelection, Proposal, Request, native},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

// An existence check followed by create_dir races both sibling conversions
// and other editors. Reserve the candidate itself before copying any files.
fn reserve_folder(root: &Path, title: &str, stop: &AtomicBool) -> Result<PathBuf, String> {
    let mut suffix = 1u64;
    loop {
        if stop.load(Ordering::Acquire) {
            return Err("Import cancelled.".into());
        }
        let name = if suffix == 1 { format!("{title}.{EXTENSION}") } else { format!("{title} ({suffix}).{EXTENSION}") };
        let folder = root.join(name);
        match fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => suffix += 1,
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// A saved project, and the stored images of its file that it does not have.
#[derive(Debug)]
pub(super) struct Imported {
    pub folder: PathBuf,
    pub left_out: Vec<String>,
}

#[cfg(test)]
impl From<PathBuf> for Imported {
    fn from(folder: PathBuf) -> Self {
        Self { folder, left_out: Vec::new() }
    }
}

/// One file of a run, and where its project goes.
pub(super) struct Job {
    pub path: PathBuf,
    /// Shown while it runs and in the result.
    pub name: String,
    /// The folder that must already be there: the projects folder, or the run's own.
    pub base: PathBuf,
    /// Subfolders of `base`, made when the project is saved.
    pub folders: Vec<String>,
    pub title: String,
    /// The content the user was shown. A file that no longer has it is not sent.
    pub sha256: Option<String>,
}

impl Job {
    /// A file the user picked: its project goes straight into the projects folder.
    pub(super) fn in_root(path: PathBuf, root: &Path) -> Self {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let title = folder_name(&Default::default(), &path.file_stem().unwrap_or_default().to_string_lossy());
        Self { path, name, base: root.to_owned(), folders: Vec::new(), title, sha256: None }
    }
}

/// The images to import beside the Original. A version has the Original's size,
/// so an image of another size is left out, and so is one stored under it.
fn children(proposal: &Proposal) -> (Vec<usize>, Vec<String>) {
    let images = &proposal.images;
    let size = images.first().map_or(0, |i| i.bytes.len());
    let name = |slot: usize| proposal.history.get(slot).map_or_else(|| format!("version {}", slot + 1), |v| v.name.clone());
    let mut children = Vec::new();
    let mut left_out = Vec::new();
    for slot in 1..images.len() {
        let length = images[slot].bytes.len();
        if length != size {
            left_out.push(format!("{} ({length} bytes, the Original has {size})", name(slot)));
            continue;
        }
        // The proposal was checked: parents exist and do not form a circle.
        let mut parent = proposal.history.get(slot).and_then(|v| v.parent);
        while parent.is_some_and(|p| images[p].bytes.len() == size) {
            parent = parent.and_then(|p| proposal.history[p].parent);
        }
        match parent {
            Some(odd) => left_out.push(format!("{} (it is stored under {}, which was left out)", name(slot), name(odd))),
            None => children.push(slot),
        }
    }
    (children, left_out)
}

pub(super) fn import_one(
    job: &Job,
    rights: Rights,
    service: &Services,
    stop: &Arc<AtomicBool>,
    progress: impl Fn(&str),
) -> Result<Imported, String> {
    let check = || {
        if stop.load(Ordering::Acquire) { Err("Import cancelled.") } else { Ok(()) }
    };
    check()?;
    let path = job.path.as_path();
    if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("ols")) || !path.is_file() {
        return Err("Choose a WinOLS project file.".into());
    }
    if !job.base.is_dir() {
        return Err("The projects folder is unavailable.".into());
    }
    let name = path.file_name().and_then(|n| n.to_str()).ok_or("Invalid project filename.")?;
    let bytes = fsio::read_bounded(path, le_core::limits::MAX_OLS_BYTES).map_err(|e| e.to_string())?;
    let sha256 = fsio::sha256_hex(&bytes);
    if job.sha256.as_ref().is_some_and(|seen| *seen != sha256) {
        return Err("The file changed after the folder was read, so it was not sent.".into());
    }
    // Only explicit WinOLS imports reach this path. Never include a parent
    // image, nearby files, or a path from the user's computer.
    let request = Request {
        inputs: vec![Input { format: Format::Ols, bytes: Arc::new(bytes) }],
        element: "image".into(),
        order: None,
        retain_inputs: true,
        responsibility_accepted: rights.accepted(),
    };
    request.check()?;
    check()?;
    progress("Converting online…");
    let proposal = service.import_project_file(&request, stop.clone())?;
    check()?;
    progress("Checking versions and maps…");
    proposal.check(&request)?;
    let (children, left_out) = children(&proposal);
    let selection = NativeSelection {
        request: &request,
        proposal: &proposal,
        original: 0,
        children: &children,
        include_maps: proposal.definition.is_some(),
        name,
    };
    selection.version_plan()?;
    check()?;
    let package = service.native_project(&selection)?;
    check()?;
    let delivered = native::validate(package, &selection)?;
    let mut properties =
        proposal.metadata.iter().map(|(k, v)| (format!("source.{k}"), v.clone())).collect::<std::collections::BTreeMap<_, _>>();
    for (key, value) in le_core::project::versions::import_record(path) {
        properties.insert(key.to_owned(), value);
    }
    le_core::project::versions::add_import_note(&mut properties, path);
    properties.insert(folder::IMPORT_SHA256.to_owned(), sha256);
    // The verified package now owns everything needed to install the project.
    // Release the large source, definition and image buffers before the final copy.
    drop(proposal);
    drop(request);
    check()?;
    progress("Saving project…");
    // Only a destination exclusively reserved by this import may be cleaned up.
    let mut parent = job.base.clone();
    parent.extend(&job.folders);
    fs::create_dir_all(&parent).map_err(|e| format!("Could not make the folder {}: {e}", parent.display()))?;
    let folder = reserve_folder(&parent, &job.title, stop)?;
    if let Err(e) = delivered.install(&folder, &job.title, &properties) {
        if let Err(why) = fs::remove_dir_all(&folder) {
            return Err(format!("{e} Could not remove the partial project at {} — {why}", folder.display()));
        }
        return Err(e);
    }
    Ok(Imported { folder, left_out })
}

#[cfg(test)]
#[test]
fn concurrent_reservations_never_overwrite_a_same_stem_project() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let existing = root.join("Same.ltproj");
    fs::create_dir(&existing).unwrap();
    fs::write(existing.join("held"), "original").unwrap();
    let stop = AtomicBool::new(false);
    let barrier = std::sync::Barrier::new(5);
    std::thread::scope(|scope| {
        for _ in 0..5 {
            scope.spawn(|| {
                barrier.wait();
                let path = reserve_folder(root, "Same", &stop).unwrap();
                assert_ne!(path, existing);
                fs::File::create_new(path.join("held")).unwrap();
            });
        }
    });
    assert_eq!(fs::read(existing.join("held")).unwrap(), b"original");
    for n in 2..=6 {
        assert!(root.join(format!("Same ({n}).ltproj")).join("held").is_file());
    }
    stop.store(true, Ordering::Release);
    assert!(reserve_folder(root, "Cancelled", &stop).is_err());
    assert!(!root.join("Cancelled.ltproj").exists());
}

#[cfg(test)]
#[test]
fn an_image_of_another_size_is_left_out_and_the_rest_is_imported() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("projects");
    fs::create_dir(&root).unwrap();
    let (fake, service) = super::fake::WinOlsFake::new(&[256, 128, 256]).shared();
    let path = dir.path().join("Car.ols");
    fs::write(&path, fake.file("car")).unwrap();
    let job = Job::in_root(path, &root);
    let done = import_one(&job, Rights::for_test(), &service, &Default::default(), |_| {}).expect("one odd image must not reject the file");
    assert_eq!(done.left_out, ["version 2 (128 bytes, the Original has 256)"]);
    let project = le_core::project::Project::open_read_only(&done.folder).unwrap();
    assert_eq!(project.versions().versions.iter().map(|v| v.name.as_str()).skip(1).collect::<Vec<_>>(), ["version 3"]);
}

#[cfg(test)]
#[test]
fn an_image_stored_under_a_left_out_image_is_left_out_too() {
    use le_services::project_import::{HistoryEntry, Image};
    let mut proposal = Proposal::default();
    // Slot 1 is stored under slot 2, which has another size; slot 3 under slot 1.
    for (n, (size, name, parent)) in
        [(8, "Factory", None), (8, "Fine", Some(2)), (4, "Small", None), (8, "Finer", Some(1)), (8, "Stage", None), (8, "Road", Some(4))]
            .into_iter()
            .enumerate()
    {
        proposal.images.push(Image {
            index: 0,
            offset: Some(n * 8),
            sha256: String::new(),
            bytes: vec![0; size],
            layout: None,
            placements: vec![],
        });
        proposal.history.push(HistoryEntry { offset: n * 8, name: name.into(), comment: String::new(), parent });
    }
    let (kept, left_out) = children(&proposal);
    assert_eq!(kept, [4, 5]);
    assert_eq!(
        left_out,
        [
            "Fine (it is stored under Small, which was left out)",
            "Small (4 bytes, the Original has 8)",
            "Finer (it is stored under Small, which was left out)",
        ]
    );
}

#[cfg(test)]
#[test]
fn a_file_that_fails_or_is_cancelled_while_saving_leaves_no_project_in_the_mirror() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("Jobs");
    fs::create_dir(&run).unwrap();
    let (fake, service) = super::fake::WinOlsFake::new(&[256]).shared();
    let path = dir.path().join("Car.ols");
    fs::write(&path, fake.file("car")).unwrap();
    let job = Job { folders: vec!["VW".into(), "Golf".into()], base: run.clone(), ..Job::in_root(path, &run) };
    for damage in [true, false] {
        let stop = Arc::new(AtomicBool::new(false));
        let result = import_one(&job, Rights::for_test(), &service, &stop, |stage| {
            if stage == "Saving project…" {
                if damage {
                    // The reviewed package changes, so the installed copy fails its checks.
                    fs::write(fake.built.lock().unwrap().as_ref().unwrap().join("extra.bin"), b"x").unwrap();
                } else {
                    stop.store(true, Ordering::Release);
                }
            }
        });
        let error = result.unwrap_err();
        assert!(error.contains(if damage { "extra.bin" } else { "cancelled" }), "{error}");
        assert_eq!(fs::read_dir(run.join("VW/Golf")).map_or(0, |d| d.count()), 0);
    }
    folder::remove_empty(&run);
    assert!(!run.exists());
}

#[cfg(test)]
#[test]
fn a_file_changed_since_the_folder_was_read_is_not_sent() {
    let dir = tempfile::tempdir().unwrap();
    let (fake, service) = super::fake::WinOlsFake::new(&[256]).shared();
    let path = dir.path().join("Car.ols");
    fs::write(&path, fake.file("car")).unwrap();
    let job = Job { sha256: Some(fsio::sha256_hex(&fake.file("was"))), ..Job::in_root(path, dir.path()) };
    let error = import_one(&job, Rights::for_test(), &service, &Default::default(), |_| {}).unwrap_err();
    assert_eq!(error, "The file changed after the folder was read, so it was not sent.");
    assert_eq!(fake.count(), 0);
}
