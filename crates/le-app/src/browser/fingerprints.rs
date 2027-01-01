//! The background pass that keeps the library's fingerprints
//! (`le_core::index::fingerprints`) in step with the project list.
//!
//! - It starts when a refresh of the project list has finished and the
//!   browser is on screen, and reads only the projects whose record is
//!   missing or out of date. The first pass over an existing library reads
//!   every saved image once and can take a long time.
//! - It never holds anything a frame waits for: the browser asks only for a
//!   count, under a lock that is never held across file work.
//! - It saves what it has every [`CHECKPOINT`] and when it stops, so a pass
//!   cut short by closing the program goes on from there next time.
//! - Browsers on the same projects folder share one pass and one cache.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use eframe::egui;
use le_core::index::Index;
use le_core::index::fingerprints::{self, Fingerprints};

use super::Browser;
use crate::app::background::Background;

/// How often a running pass writes the cache file.
const CHECKPOINT: Duration = Duration::from_secs(60);

/// How often a running pass asks for a repaint, so that the count moves.
const SHOWN_EVERY: Duration = Duration::from_secs(1);

/// The passes of this process, so that two browsers on one folder share one.
static PASSES: Mutex<Vec<Weak<Shared>>> = Mutex::new(Vec::new());

struct Shared {
    root: PathBuf,
    file: PathBuf,
    /// Held by the pass for a moment at a time and by a search while it picks
    /// its candidates. Never taken on a frame.
    prints: Arc<Mutex<Fingerprints>>,
    /// Projects this program changed since their record was made, by their
    /// path in the index. A search does not trust their records until the
    /// pass has looked. Locked alone, or after `prints`.
    changed: Arc<Mutex<BTreeSet<String>>>,
    state: Mutex<State>,
    /// One save at a time, so that an older state of the cache is never
    /// written over a newer one when a job ends as the next begins.
    saving: Mutex<()>,
}

#[derive(Default)]
struct State {
    browsers: usize,
    /// The newest project list to cover, and whether it is a complete one
    /// (records of projects it does not name may then be dropped).
    wanted: Option<(Arc<Index>, bool)>,
    job: Option<Background<()>>,
    /// The job has decided to end: a new request needs a new job.
    ending: bool,
    /// The cache file has been read into `prints`.
    loaded: bool,
    /// Projects the running job still has to look at.
    left: usize,
}

/// One browser's hold on the pass for its projects folder.
pub(super) struct Handle {
    shared: Arc<Shared>,
    /// A refresh of the project list finished since the pass was last told.
    due: bool,
}

/// What a search may use: the project list as the browser shows it and the
/// fingerprints as they are when the search runs.
#[derive(Clone)]
pub(super) struct View {
    pub root: PathBuf,
    pub index: Arc<Index>,
    pub prints: Arc<Mutex<Fingerprints>>,
    pub changed: Arc<Mutex<BTreeSet<String>>>,
}

impl View {
    /// Keep to the list the browser shows now.
    pub(super) fn follow(&mut self, index: &Arc<Index>) {
        if !Arc::ptr_eq(&self.index, index) {
            self.index = index.clone();
        }
    }
}

impl Handle {
    /// `None` without a projects folder or without a place for the cache: a
    /// pass that could not be kept would read the whole library on every start.
    pub(super) fn open(root: Option<&Path>, index_file: Option<&Path>) -> Option<Self> {
        // Tests that show a browser never start a pass: it would read their
        // temporary projects while they move and remove them, and write a
        // cache beside the real index.
        if cfg!(test) {
            return None;
        }
        Some(Self::attach(root?, fingerprints::file_beside(index_file?)))
    }

    /// Join the pass for this folder and cache file, or set one up.
    fn attach(root: &Path, file: PathBuf) -> Self {
        let mut passes = PASSES.lock().unwrap();
        passes.retain(|pass| pass.strong_count() > 0);
        let shared = passes.iter().filter_map(Weak::upgrade).find(|pass| pass.root == root && pass.file == file).unwrap_or_else(|| {
            let shared = Arc::new(Shared {
                root: root.to_owned(),
                file,
                prints: Arc::new(Mutex::new(Fingerprints::empty(root))),
                changed: Default::default(),
                state: Default::default(),
                saving: Mutex::new(()),
            });
            passes.push(Arc::downgrade(&shared));
            shared
        });
        shared.state.lock().unwrap().browsers += 1;
        Self { shared, due: false }
    }

    pub(super) fn index_refreshed(&mut self) {
        self.due = true;
    }

    /// This program changed a project: its record is not trusted until the
    /// pass has looked at it again, whatever its summary's stamp says.
    pub(super) fn project_changed(&self, relative: &Path) {
        let rel = relative.iter().map(|part| part.to_string_lossy()).collect::<Vec<_>>().join("/");
        self.shared.changed.lock().unwrap().insert(rel);
    }

    pub(super) fn view(&self, index: Arc<Index>) -> View {
        View { root: self.shared.root.clone(), index, prints: self.shared.prints.clone(), changed: self.shared.changed.clone() }
    }

    /// How many projects the pass still has to look at, while one runs.
    pub(super) fn left(&self) -> Option<usize> {
        let mut state = self.shared.state.lock().unwrap();
        if state.job.as_ref().is_some_and(|job| job.poll().is_some()) {
            // Ended, or it never started or stopped on a fault: either way it is over.
            state.job = None;
        }
        (state.job.is_some() && !state.ending && state.left > 0).then_some(state.left)
    }

    /// Have the pass cover this project list, starting one when none runs.
    fn cover(&self, ctx: &egui::Context, index: Arc<Index>, complete: bool) {
        let mut state = self.shared.state.lock().unwrap();
        state.wanted = Some((index, complete));
        // A job that has answered is over, whether it ended or stopped on a fault.
        let over = state.job.as_ref().is_none_or(|job| job.poll().is_some());
        if over || state.ending {
            state.ending = false;
            let (shared, wake) = (self.shared.clone(), ctx.clone());
            state.job = Some(Background::spawn(ctx, "lt-fingerprints", move || run(&shared, &wake)));
        }
    }
}

#[cfg(test)]
impl Handle {
    /// Wait for the running job to end.
    fn wait(&self) {
        let job = self.shared.state.lock().unwrap().job.take();
        if let Some(job) = job {
            assert_eq!(job.wait(Duration::from_secs(120)), Some(Ok(())));
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.shared.state.lock().unwrap().browsers -= 1;
    }
}

impl Browser {
    /// Start or extend the pass once a refresh of the list has finished. Called
    /// on a frame, so a browser that is never shown reads nothing.
    pub(super) fn poll_fingerprints(&mut self, ctx: &egui::Context) {
        let Some(handle) = &mut self.fingerprints else { return };
        if handle.due && self.refreshing.is_none() {
            handle.due = false;
            // After an incomplete scan the list may lack projects that are
            // only out of reach: their records are kept.
            handle.cover(ctx, self.index.clone(), self.scan_problem.is_none());
        }
    }

    /// How many projects are still to be fingerprinted, while the pass runs.
    pub(super) fn fingerprinting(&self) -> Option<usize> {
        self.fingerprints.as_ref()?.left()
    }
}

/// "1 project" or "5 projects".
pub(super) fn projects(count: usize) -> String {
    if count == 1 { "1 project".to_owned() } else { format!("{count} projects") }
}

fn run(shared: &Shared, wake: &egui::Context) {
    let mut unsaved = false;
    let mut saved = Instant::now();
    let mut shown = Instant::now();
    loop {
        let (index, complete, load) = {
            let mut state = shared.state.lock().unwrap();
            let wanted = if state.browsers == 0 { None } else { state.wanted.take() };
            let Some((index, complete)) = wanted else {
                // Decided under the lock, so a request made from now on starts a new job.
                state.ending = true;
                state.left = 0;
                break;
            };
            (index, complete, !std::mem::replace(&mut state.loaded, true))
        };
        if load {
            remove_stale_temporaries(&shared.file);
            if let Some(kept) = Fingerprints::load(&shared.file, &shared.root) {
                *shared.prints.lock().unwrap() = kept;
            }
        }
        let todo: Vec<usize> = {
            // Taken in this order here and by a search, and emptied only
            // under the first: a search sees a changed project either in the
            // list or without its stamp, never as if it were up to date.
            let mut prints = shared.prints.lock().unwrap();
            let changed = std::mem::take(&mut *shared.changed.lock().unwrap());
            for rel in &changed {
                unsaved |= prints.forget_stamp(rel);
            }
            if complete {
                let listed = |rel: &str| index.entries.binary_search_by(|e| e.rel_path.as_str().cmp(rel)).is_ok();
                unsaved |= prints.retain(|p| listed(&p.rel_path)) > 0;
            }
            index.entries.iter().enumerate().filter(|(_, e)| prints.needs_reading(e)).map(|(i, _)| i).collect()
        };
        for (n, &i) in todo.iter().enumerate() {
            {
                let mut state = shared.state.lock().unwrap();
                state.left = todo.len() - n;
                // A newer list, or nobody left to work for: the outer loop decides.
                if state.browsers == 0 || state.wanted.is_some() {
                    break;
                }
            }
            let entry = &index.entries[i];
            let known = shared.prints.lock().unwrap().project(&entry.rel_path).cloned();
            let read = fingerprints::read_project(&shared.root, entry, known.as_ref());
            if known.as_ref() != Some(&read.record) {
                shared.prints.lock().unwrap().put(read.record);
                unsaved = true;
            }
            if unsaved && saved.elapsed() >= CHECKPOINT {
                save(shared);
                (unsaved, saved) = (false, Instant::now());
            }
            if shown.elapsed() >= SHOWN_EVERY {
                wake.request_repaint();
                shown = Instant::now();
            }
        }
        shared.state.lock().unwrap().left = 0;
    }
    if unsaved {
        save(shared);
    }
}

/// The cache is only a cache: a write that fails costs a later pass, no more.
fn save(shared: &Shared) {
    let _one_at_a_time = shared.saving.lock().unwrap();
    let encoded = shared.prints.lock().unwrap().encode();
    if let Ok(bytes) = encoded {
        let _ = Fingerprints::write_encoded(&shared.file, &bytes);
    }
}

/// A program closed in the middle of a save leaves its temporary file behind.
/// They are large, so old ones are cleared before the cache is read. A young
/// one may be another running editor's save, and is left alone.
fn remove_stale_temporaries(file: &Path) {
    let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else { return };
    let prefix = format!(".{}.tmp-", name.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age > 10 * CHECKPOINT));
        if old && entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::extensions::tests::TempDir;
    use le_core::project::{Project, VersionProps};

    fn listed(root: &Path) -> Arc<Index> {
        let mut index = Index::empty(root);
        index.refresh(root);
        Arc::new(index)
    }

    #[test]
    fn a_pass_reads_the_listed_projects_keeps_its_cache_and_looks_again_only_at_what_changed() {
        let dir = TempDir::new("fingerprint-pass");
        let root = dir.0.join("projects");
        let file = dir.0.join("cache").join("0123.fingerprints.json");
        let mut a = Project::create(&root.join("a.ltproj"), "A", vec![1; 4096]).unwrap();
        drop(Project::create(&root.join("b.ltproj"), "B", vec![2; 4096]).unwrap());
        let ctx = egui::Context::default();
        // A browser in a test never starts a pass by itself.
        assert!(Handle::open(Some(&root), Some(&file)).is_none());

        let pass = Handle::attach(&root, file.clone());
        let view = pass.view(listed(&root));
        assert_eq!(pass.left(), None);
        pass.cover(&ctx, listed(&root), true);
        pass.wait();
        assert_eq!((view.prints.lock().unwrap().image_count(), pass.left()), (2, None));
        assert_eq!(Fingerprints::load(&file, &root).as_ref(), Some(&*view.prints.lock().unwrap()));
        // A second browser on the same folder joins the same pass.
        assert!(Arc::ptr_eq(&Handle::attach(&root, file.clone()).shared, &pass.shared));

        // A project this program changed is not trusted until the pass has looked at it.
        let base = a.root_version_id().to_string();
        a.import_version(&base, 0, vec![3; 4096], VersionProps::named("Stage 1")).unwrap();
        drop(a);
        pass.project_changed(Path::new("a.ltproj"));
        assert!(view.changed.lock().unwrap().contains("a.ltproj"));
        let index = listed(&root);
        pass.cover(&ctx, index.clone(), true);
        pass.wait();
        assert!(view.changed.lock().unwrap().is_empty());
        assert_eq!(view.prints.lock().unwrap().image_count(), 3);
        assert!(index.entries.iter().all(|e| !view.prints.lock().unwrap().needs_reading(e)));

        // A project missing from an incomplete list keeps its record; from a complete one it goes.
        std::fs::remove_dir_all(root.join("b.ltproj")).unwrap();
        pass.cover(&ctx, listed(&root), false);
        pass.wait();
        assert!(view.prints.lock().unwrap().project("b.ltproj").is_some());
        pass.cover(&ctx, listed(&root), true);
        pass.wait();
        assert!(view.prints.lock().unwrap().project("b.ltproj").is_none());
        assert_eq!(Fingerprints::load(&file, &root).unwrap().image_count(), 2);

        // The next run starts from the saved cache: with nothing changed it has nothing to write.
        drop((pass, view));
        let written = std::fs::metadata(&file).unwrap().modified().unwrap();
        let next = Handle::attach(&root, file.clone());
        next.cover(&ctx, listed(&root), true);
        next.wait();
        assert_eq!(next.view(listed(&root)).prints.lock().unwrap().image_count(), 2);
        assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), written);
    }
}
