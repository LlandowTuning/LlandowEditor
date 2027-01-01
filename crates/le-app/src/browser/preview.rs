//! Extra details for the selected row, loaded independently of the index.
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use eframe::egui;
use le_core::project::attachments::{Attachment, read_attachments};

use crate::app::background::Background;

/// What the side panel shows that the index does not hold, read from the
/// project folder when it is selected.
pub(super) struct Facts {
    pub(super) linked: Vec<Attachment>,
    /// Checksum blocks defined, or why they could not be read.
    pub(super) checksum_blocks: Result<usize, String>,
    /// The saved identification answer, as one line.
    pub(super) identity: Option<String>,
    /// `createdBy` and `writtenBy` of `project.json`, as "App version".
    pub(super) created_by: Option<String>,
    pub(super) written_by: Option<String>,
}

#[derive(Clone)]
struct Request {
    project: PathBuf,
    here: Option<PathBuf>,
    elsewhere: Vec<PathBuf>,
    has_summary: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Location {
    Here,
    /// Index of the open root, which may use a different spelling to the catalogue.
    Elsewhere(usize),
    Closed,
}

struct Reply {
    location: Location,
    facts: Option<Facts>,
}

struct Pending {
    rx: Background<Reply>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
pub(super) type ReadHook = Arc<dyn Fn(&Path) + Send + Sync>;

/// One read at a time. While an obsolete read finishes, the current UI
/// selection is the only pending request, even after many quick clicks.
#[derive(Default)]
pub(super) struct Preview {
    request: Option<Request>,
    pending: Option<Pending>,
    result: Option<Result<Reply, String>>,
    #[cfg(test)]
    pub(super) before_read: Option<ReadHook>,
}

impl Preview {
    pub(super) fn clear(&mut self) {
        self.request = None;
        self.result = None;
        if let Some(job) = &self.pending {
            job.cancelled.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn update(
        &mut self,
        ctx: &egui::Context,
        project: &Path,
        here: Option<&Path>,
        elsewhere: &[PathBuf],
        has_summary: bool,
        known: Option<Location>,
    ) -> Location {
        if self
            .request
            .as_ref()
            .is_some_and(|r| r.project != project || r.here.as_deref() != here || r.elsewhere != elsewhere || r.has_summary != has_summary)
        {
            self.clear();
        }
        self.poll();
        if self.request.is_none() && self.pending.is_none() {
            let request = Request { project: project.into(), here: here.map(Path::to_owned), elsewhere: elsewhere.to_vec(), has_summary };
            self.start(ctx.clone(), request, known);
        }
        if self.pending.is_some() {
            // The worker normally wakes the viewport. Also recover on a disconnected worker.
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        match &self.result {
            Some(Ok(reply)) => reply.location,
            _ => known.unwrap_or(Location::Closed),
        }
    }

    fn start(&mut self, ctx: egui::Context, request: Request, known: Option<Location>) {
        self.request = Some(request.clone());
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        #[cfg(test)]
        let before_read = self.before_read.clone();
        let rx = Background::spawn(&ctx, "lt-preview", move || {
            let proceed = || {
                let active = !stop.load(Ordering::Relaxed);
                #[cfg(test)]
                if active && let Some(hook) = &before_read {
                    hook(&request.project);
                    return !stop.load(Ordering::Relaxed);
                }
                active
            };
            let location =
                known.unwrap_or_else(|| Location::resolve(&request.project, request.here.as_deref(), &request.elsewhere, proceed));
            let facts = if request.has_summary { read_facts(&request.project, proceed) } else { None };
            Reply { location, facts }
        });
        self.pending = Some(Pending { rx, cancelled });
    }

    fn poll(&mut self) {
        let Some(job) = &self.pending else { return };
        let Some(result) = job.rx.poll() else { return };
        let result = result.map_err(|failed| failed.message("Could not load the project preview."));
        if !job.cancelled.load(Ordering::Relaxed) {
            self.result = Some(result);
        }
        self.pending = None;
    }

    pub(super) fn facts(&self) -> Result<Option<&Facts>, &str> {
        match &self.result {
            Some(Ok(reply)) => Ok(reply.facts.as_ref()),
            Some(Err(error)) => Err(error),
            None => Ok(None),
        }
    }
}

impl Location {
    /// Resolve the selected folder at most once, including for an open
    /// requested before the background preview is ready.
    pub(super) fn resolve(project: &Path, here: Option<&Path>, elsewhere: &[PathBuf], proceed: impl Fn() -> bool) -> Self {
        if !proceed() {
            return Self::Closed;
        }
        let Ok(project) = project.canonicalize() else { return Self::Closed };
        let matches = |p: &Path| proceed() && p.canonicalize().is_ok_and(|other| project == other);
        if here.is_some_and(matches) {
            Self::Here
        } else if let Some(i) = elsewhere.iter().position(|p| matches(p)) {
            Self::Elsewhere(i)
        } else {
            Self::Closed
        }
    }
}

/// Read at most two files concurrently. Keep the same bounded, confined
/// readers and check cancellation before each network operation.
fn read_facts(root: &Path, proceed: impl Fn() -> bool + Sync) -> Option<Facts> {
    if !proceed() {
        return None;
    }
    std::thread::scope(|scope| {
        let details = || read_description(root, &proceed);
        let helper = std::thread::Builder::new().name("lt-preview-description".into()).spawn_scoped(scope, details);
        let checksum_blocks = le_core::project::checksums::load(root).map(|f| f.blocks.len()).map_err(|e| e.to_string());
        if !proceed() {
            return None;
        }
        let linked = read_attachments(root);
        let Description { identity, created_by, written_by } = match helper {
            Ok(thread) => thread.join().expect("preview worker panicked"),
            Err(_) => details(),
        }?;
        Some(Facts { linked, checksum_blocks, identity, created_by, written_by })
    })
}

struct Description {
    identity: Option<String>,
    created_by: Option<String>,
    written_by: Option<String>,
}

fn read_description(root: &Path, proceed: impl Fn() -> bool) -> Option<Description> {
    if !proceed() {
        return None;
    }
    let identity = le_core::project::fsio::read_confined(root, &root.join("identity.json"), le_core::limits::MAX_PROJECT_JSON_BYTES)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        // One from a newer build is not read.
        .filter(|v| le_core::project::schema::check(&root.join("identity.json"), v).is_ok())
        .and_then(|v| le_services::identify::Outcome::from_saved(&v["result"]))
        .map(|o| crate::services::ident::describe(&o));
    if !proceed() {
        return None;
    }
    let manifest =
        le_core::project::fsio::read_confined(root, &root.join(le_core::project::MANIFEST), le_core::limits::MAX_PROJECT_JSON_BYTES)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    let by = |key: &str| -> Option<String> {
        let by: le_core::project::WrittenBy = serde_json::from_value(manifest.as_ref()?.get(key)?.clone()).ok()?;
        Some(by.to_string())
    };
    Some(Description { identity, created_by: by("createdBy"), written_by: by("writtenBy") })
}
