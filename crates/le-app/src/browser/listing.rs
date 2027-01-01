//! One writer per browser. Keep its snapshot usable while the next one is
//! built, even when a project changes while the browser is out of view.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use super::Browser;
use eframe::egui;
use le_core::index::Index;

// A burst of edits to many different projects is cheaper to handle as
// one rebuild. A normal incremental scan could miss same-timestamp edits.
const MAX_PENDING_ROWS: usize = 128;

pub(super) fn project_count(index: &Index) -> String {
    let count = index.entries.len();
    if count == 1 { "1 project".to_owned() } else { format!("{count} projects") }
}

#[derive(Default)]
struct Work {
    scan: bool,
    rebuild: bool,
    changed: BTreeSet<PathBuf>,
}

impl Work {
    fn pending(&self) -> bool {
        self.scan || !self.changed.is_empty()
    }

    fn request(&mut self, request: Request<'_>) {
        match request {
            Request::Open | Request::Scan | Request::Compare => self.scan = true,
            Request::Changed(path) => {
                if !self.rebuild && self.changed.insert(path.to_owned()) && self.changed.len() > MAX_PENDING_ROWS {
                    self.changed.clear();
                    self.rebuild = true;
                    self.scan = true;
                }
            }
        }
    }
}

enum Request<'a> {
    Open,
    Compare,
    Scan,
    Changed(&'a Path),
}

/// Only swap small messages under the lock. Neither file access nor copying
/// entries takes place while it is held.
#[derive(Default)]
struct Queue {
    work: Work,
    cached: Option<Arc<Index>>,
    closed: bool,
}

pub(crate) struct Finished {
    pub(crate) index: Arc<Index>,
    status: String,
    pub(crate) problem: Option<String>,
    scanned: bool,
}

pub(crate) enum IndexUpdate {
    Cached(Arc<Index>),
    Done(Option<Finished>),
}

pub(crate) struct Refresh {
    queue: Arc<Mutex<Queue>>,
    done: mpsc::Receiver<Finished>,
}

impl Drop for Refresh {
    fn drop(&mut self) {
        self.queue.lock().unwrap().closed = true;
    }
}

impl Refresh {
    /// The picker can read a saved list but only the browser writes the cache.
    pub(crate) fn compare(root: PathBuf, file: Option<PathBuf>, index: Arc<Index>) -> std::io::Result<Self> {
        Self::start(root, file, index, Request::Compare)
    }

    pub(crate) fn poll(&self, ctx: &egui::Context) -> Option<IndexUpdate> {
        match self.done.try_recv() {
            Ok(result) => Some(IndexUpdate::Done(Some(result))),
            Err(mpsc::TryRecvError::Disconnected) => Some(IndexUpdate::Done(None)),
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                self.queue.lock().unwrap().cached.take().map(IndexUpdate::Cached)
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn wait(self) -> Option<Finished> {
        self.done.recv().ok()
    }

    fn start(root: PathBuf, file: Option<PathBuf>, index: Arc<Index>, request: Request<'_>) -> std::io::Result<Self> {
        let compare = matches!(request, Request::Compare);
        let load = matches!(request, Request::Open) || (compare && index.entries.is_empty());
        let queue = Arc::new(Mutex::new(Queue::default()));
        queue.lock().unwrap().work.request(request);
        let worker = queue.clone();
        let (tx, done) = mpsc::channel();
        std::thread::Builder::new().name("lt-index".into()).spawn(move || {
            let mut index = index;
            if load && let Some(saved) = file.as_deref().and_then(|f| Index::load(f, &root)) {
                index = Arc::new(saved);
                worker.lock().unwrap().cached = Some(index.clone());
            }
            run(&root, file.as_deref().filter(|_| !compare), index, worker, tx);
        })?;
        Ok(Self { queue, done })
    }
}

fn run(root: &Path, file: Option<&Path>, mut index: Arc<Index>, queue: Arc<Mutex<Queue>>, tx: mpsc::Sender<Finished>) {
    let mut checked = None;
    let mut problem = None;
    loop {
        let work = {
            let mut q = queue.lock().unwrap();
            if q.closed {
                return;
            }
            std::mem::take(&mut q.work)
        };
        let next = Arc::make_mut(&mut index);
        if work.rebuild {
            // Force a reread without losing the last usable rows on an outage.
            for entry in &mut next.entries {
                entry.stamp = None;
            }
        }
        if work.scan {
            let start = Instant::now();
            match next.try_refresh(root) {
                Ok(stats) => {
                    checked = Some((stats.read, start.elapsed()));
                    problem = None;
                }
                Err(e) => {
                    checked = None;
                    problem = Some(format!("Project list incomplete. Cached entries may be out of date. {e}"));
                }
            }
        }
        for path in work.changed {
            next.update_one(root, &path);
        }

        // A newer request can arrive during either the scan or the save.
        // Finish it on this same snapshot before handing ownership back.
        {
            let q = queue.lock().unwrap();
            if q.closed {
                return;
            }
            if q.work.pending() {
                continue;
            }
        }
        if let Some(file) = file.filter(|_| problem.is_none()) {
            let _ = index.save(file);
        }
        let mut status = project_count(&index);
        if let Some((read, took)) = checked {
            status.push_str(&format!(" · checked in {:.1} s", took.as_secs_f64()));
            if read != 0 {
                status.push_str(&format!(" · {read} updated"));
            }
        }
        let mut q = queue.lock().unwrap();
        if q.work.pending() {
            continue;
        }
        // Sending and closing share the enqueue lock. A concurrent submitter
        // either extends this job or can take its completed snapshot at once.
        let _ = tx.send(Finished { index, status, scanned: checked.is_some() || problem.is_some(), problem });
        q.closed = true;
        let unused = q.cached.take();
        drop(q);
        drop(unused);
        return;
    }
}

impl Browser {
    pub fn set_root(&mut self, root: Option<PathBuf>, index_file: Option<PathBuf>) {
        // A slow network folder must not delay the next folder's cached list.
        // Dropping the receiver also retires the old writer before publication.
        self.refreshing = None;
        self.library = None;
        self.deleted = None;
        self.root = root;
        self.index_file = index_file;
        self.fingerprints = super::fingerprints::Handle::open(self.root.as_deref(), self.index_file.as_deref());
        self.selected = None;
        self.at_version = None;
        // Do not make the new folder wait on a stalled share.
        self.preview = Default::default();
        self.confirm_delete = None;
        self.restore_hint = None;
        self.editing = None;
        self.filter_editor = None;
        self.problem = None;
        self.scan_problem = None;
        self.rows_stale = true;
        self.index = Arc::new(Index::empty(self.root.as_deref().unwrap_or(Path::new(""))));
        if self.root.is_some() {
            self.request_index(Request::Open);
        } else {
            self.status.clear();
        }
    }

    pub fn refresh(&mut self) {
        self.request_index(Request::Scan);
    }

    /// The saved summary may have changed even if its timestamp has not.
    pub fn project_changed(&mut self, path: &Path) {
        let Some(relative) = self.root.as_deref().and_then(|root| path.strip_prefix(root).ok()) else { return };
        if relative.as_os_str().is_empty() {
            return;
        }
        if self.selected.as_deref().is_some_and(|selected| Path::new(selected) == relative) {
            self.forget_facts();
        }
        if let Some(fingerprints) = &self.fingerprints {
            fingerprints.project_changed(relative);
        }
        self.request_index(Request::Changed(path));
    }

    fn request_index(&mut self, request: Request<'_>) {
        let Some(root) = self.root.clone() else { return };
        if let Some(job) = &self.refreshing {
            let mut q = job.queue.lock().unwrap();
            if !q.closed {
                q.work.request(request);
                return;
            }
            drop(q);
            self.finish_index(job.done.try_recv().ok());
        }
        self.status = format!("{} · checking for changes…", project_count(&self.index));
        // Do not overwrite a complete disk snapshot with a partial one
        // on a subsequent single-row change.
        let cache = self.index_file.clone().filter(|_| self.scan_problem.is_none() || !matches!(request, Request::Changed(_)));
        self.refreshing = match Refresh::start(root, cache, self.index.clone(), request) {
            Ok(job) => Some(job),
            Err(e) => {
                self.status = format!("Could not start the project list update. {e}");
                None
            }
        };
    }

    fn finish_index(&mut self, finished: Option<Finished>) {
        self.refreshing = None;
        if let Some(result) = finished {
            self.index = result.index;
            self.rows_stale = true;
            if let Some(fingerprints) = &mut self.fingerprints {
                fingerprints.index_refreshed();
            }
            if result.scanned {
                self.scan_problem = result.problem;
                if self.scan_problem.is_none() {
                    self.forget_facts();
                }
            }
            self.status = result.status;
        } else {
            self.status = "The project list update stopped.".into();
        }
    }

    pub(super) fn poll_refresh(&mut self, ctx: &egui::Context) {
        self.poll_fingerprints(ctx);
        let Some(job) = &self.refreshing else { return };
        match job.poll(ctx) {
            Some(IndexUpdate::Cached(index)) => {
                self.index = index;
                self.rows_stale = true;
                self.status = format!("{} · checking for changes…", project_count(&self.index));
            }
            Some(IndexUpdate::Done(result)) => self.finish_index(result),
            None => {}
        }
    }

    #[cfg(test)]
    pub fn wait_for_refresh(&mut self) {
        if let Some(job) = self.refreshing.take() {
            self.finish_index(job.wait());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::extensions::tests::TempDir;
    use le_core::index::keys;
    use le_core::project::Project;

    #[test]
    fn repeated_updates_coalesce_and_the_pending_set_is_bounded() {
        let mut work = Work::default();
        for _ in 0..200 {
            work.request(Request::Changed(Path::new("A.ltproj")));
        }
        assert_eq!(work.changed.len(), 1);
        assert!(!work.scan);
        for i in 0..MAX_PENDING_ROWS {
            work.request(Request::Changed(Path::new(&format!("{i}.ltproj"))));
        }
        assert!(work.scan && work.rebuild && work.changed.is_empty());
    }

    /// Hold a scan just before its last check for pending edits.
    fn held_scan(root: &Path) -> (Browser, Arc<Mutex<Queue>>, mpsc::Sender<Finished>) {
        let mut browser = Browser::new(None, None, vec![], None, false);
        browser.root = Some(root.to_owned());
        let queue = Arc::new(Mutex::new(Queue::default()));
        let (tx, done) = mpsc::channel();
        browser.refreshing = Some(Refresh { queue: queue.clone(), done });
        (browser, queue, tx)
    }

    #[test]
    fn edits_during_a_scan_and_after_it_finishes_survive_without_a_ui_frame() {
        let dir = TempDir::new("index-edits");
        let root = &dir.0;
        let cache = root.join("index.json");
        let mut first = Project::create(&root.join("A.ltproj"), "A", vec![1; 32]).unwrap();
        let mut second = Project::create(&root.join("B.ltproj"), "B", vec![2; 32]).unwrap();
        let mut scanned = Index::empty(root);
        scanned.refresh(root);
        let (mut browser, queue, tx) = held_scan(root);
        browser.index_file = Some(cache.clone());
        first.set_property(keys::MAKE, "First").unwrap();
        browser.project_changed(first.root());
        run(root, Some(&cache), Arc::new(scanned), queue, tx);
        second.set_property(keys::MAKE, "Second").unwrap();
        browser.project_changed(second.root());
        browser.wait_for_refresh();
        assert_eq!(browser.entries()[0].property(keys::MAKE), "First");
        assert_eq!(browser.entries()[1].property(keys::MAKE), "Second");
        assert_eq!(Index::load(&cache, root).unwrap().entries, browser.entries());
    }

    #[test]
    fn an_unreachable_share_keeps_its_list_and_cache_until_a_successful_refresh() {
        let dir = TempDir::new("offline-cache");
        let root = dir.0.join("projects");
        let cache = dir.0.join("cache.json");
        let project = root.join("Test.ltproj");
        let p = Project::create(&project, "Test", vec![8; 32]).unwrap();
        drop(p);
        let mut b = Browser::new(Some(root.clone()), Some(cache.clone()), vec![], None, false);
        b.wait_for_refresh();
        assert_eq!(b.entries().len(), 1);
        let saved = std::fs::read(&cache).unwrap();
        let offline = dir.0.join("unavailable");
        std::fs::rename(&root, &offline).unwrap();
        b.set_root(Some(root.clone()), Some(cache.clone()));
        b.wait_for_refresh();
        assert!(b.scan_problem.is_some());
        assert_eq!(b.entries().len(), 1);
        assert_eq!(std::fs::read(&cache).unwrap(), saved);
        b.project_changed(&project);
        b.wait_for_refresh();
        assert!(b.scan_problem.is_some());
        assert_eq!(b.entries().len(), 1);
        assert_eq!(std::fs::read(&cache).unwrap(), saved);

        std::fs::rename(&offline, &root).unwrap();
        b.refresh();
        b.wait_for_refresh();
        assert!(b.scan_problem.is_none());
        assert_eq!(b.entries()[0].name(), "Test");
    }

    #[test]
    fn switching_folders_disconnects_the_old_scan_without_waiting_for_it() {
        let dir = TempDir::new("index-switch");
        let old = dir.0.join("old");
        let new = dir.0.join("new");
        let cache = dir.0.join("old.json");
        let (mut browser, queue, tx) = held_scan(&old);
        browser.set_root(Some(new.clone()), None);
        browser.wait_for_refresh();
        run(&old, Some(&cache), Arc::new(Index::empty(&old)), queue, tx);
        assert_eq!(browser.index.root, new.to_string_lossy());
        assert!(!cache.exists());
    }
}
