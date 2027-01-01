//! A second desktop launch hands its paths to the current user's Workspace.
//! Senders serialize on sender.lock. While the owner holds starting.lock,
//! acceptance means a durable queue entry that survives an update restart.
//! Once the Workspace is ready, it acknowledges each open.json as before.
use super::args::Args;
use le_core::project::fsio;
use std::collections::VecDeque;
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MAX_BYTES: u64 = 256 * 1024;
const MAX_QUEUED: usize = 64;

#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Request {
    Workspace,
    Projects(Vec<PathBuf>),
    Create { root: PathBuf, bin: PathBuf },
    Binary(PathBuf),
}

impl Request {
    pub(crate) fn from_args(args: &Args) -> io::Result<Self> {
        let Some(path) = &args.path else {
            if args.new_project.is_some() {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "--new-project needs the .bin file to import"));
            }
            return Ok(Self::Workspace);
        };
        // The caller may be a script with a different working directory.
        // Do not open project files until the receiving editor is ready.
        let path = std::path::absolute(path)?;
        if let Some(root) = &args.new_project {
            return Ok(Self::Create { root: std::path::absolute(root)?, bin: path });
        }
        if !super::args::is_project(&path) {
            return Ok(Self::Binary(path));
        }
        let mut paths = vec![path];
        for p in &args.additional_projects {
            paths.push(std::path::absolute(p)?);
        }
        Ok(Self::Projects(paths))
    }
}

pub(crate) enum Route {
    Start(Option<Inbox>),
    Delivered,
}

pub(crate) fn route(args: &Args, request: &Request) -> io::Result<Route> {
    if args.bench.is_some() || args.ungated || (args.size_given && args.path.is_none()) {
        return Ok(Route::Start(None));
    }
    #[cfg(windows)]
    let dir = std::env::var_os("LOCALAPPDATA").filter(|s| !s.is_empty()).map(|s| PathBuf::from(s).join("LlandowEditor"));
    #[cfg(not(windows))]
    let dir = super::settings::config_dir();
    let Some(dir) = dir else { return Ok(Route::Start(None)) };
    // Keep the open editor, the tuning build and development services apart.
    // Extension arguments are never sent to another process.
    let exe = std::env::current_exe()?;
    let profile = (exe.file_name(), cfg!(feature = "test-services"), &args.extension_options);
    let key = fsio::sha256_hex(&serde_json::to_vec(&profile)?);
    let dir = dir.join("workspace").join(&key[..24]);
    let locks = match Locks::open(&dir) {
        Ok(locks) => locks,
        Err(e) => {
            // An unwritable settings folder must not prevent local editing.
            eprintln!("Workspace forwarding is unavailable. {e}");
            return Ok(Route::Start(None));
        }
    };
    let mut queued = None;
    let route = locks.connect(&dir, request, Duration::from_secs(15), &mut queued)?;
    // Only the second process waits. Both of its locks have been dropped,
    // so the first process can complete startup or hand off to an update.
    if let Some(path) = queued {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) && path.is_file() {
            std::thread::sleep(Duration::from_millis(100));
        }
        if path.is_file() {
            let _ = rfd::MessageDialog::new()
                .set_title("LlandowEditor Workspace")
                .set_description("LlandowEditor is still starting. Your request is saved and will open when the Workspace is ready, including after an update.")
                .show();
        }
    }
    Ok(route)
}

pub(crate) struct Inbox {
    starting: Option<File>,
    _owner: File,
    pending: PathBuf,
    queued: VecDeque<PathBuf>,
    /// Leave creation requests on disk while an earlier import is open.
    /// Other launches can still be handled in the meantime.
    waiting_creates: VecDeque<PathBuf>,
    ready: Arc<AtomicBool>,
    stop: Option<std::sync::mpsc::Sender<()>>,
}

fn lock_file(path: &Path) -> io::Result<File> {
    File::options().read(true).write(true).create(true).truncate(false).open(path)
}

fn claim(file: &File) -> io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// Entries are immutable and sorted by position, independent of the system clock.
fn queue(dir: &Path) -> io::Result<VecDeque<PathBuf>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(digits) = name.to_str().and_then(|s| s.strip_prefix("queued-")).and_then(|s| s.strip_suffix(".json")) else { continue };
        if digits.len() == 20 && digits.bytes().all(|b| b.is_ascii_digit()) {
            entries.push(entry.path());
            if entries.len() > MAX_QUEUED {
                return Err(io::Error::other("Too many queued Workspace requests."));
            }
        }
    }
    entries.sort_unstable();
    Ok(entries.into())
}

/// During startup the sender allocates positions under sender.lock. Once
/// starting.lock is released, only the Workspace adds entries.
fn queue_position(dir: &Path) -> io::Result<PathBuf> {
    let entries = queue(dir)?;
    if entries.len() >= MAX_QUEUED {
        return Err(io::Error::other("The Workspace launch queue is full. Try again when the editor opens."));
    }
    let next = match entries.back() {
        None => 1,
        Some(last) => last
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix("queued-"))
            .and_then(|s| s.parse::<u64>().ok())
            .and_then(|v| v.checked_add(1))
            .ok_or_else(|| io::Error::other("Invalid Workspace queue position."))?,
    };
    Ok(dir.join(format!("queued-{next:020}.json")))
}

fn enqueue(dir: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let path = queue_position(dir)?;
    fsio::atomic_write(&path, bytes)?;
    Ok(path)
}

#[cfg(test)]
pub(crate) fn connect(dir: &Path, request: &Request, timeout: Duration) -> io::Result<Route> {
    Locks::open(dir)?.connect(dir, request, timeout, &mut None)
}

struct Locks {
    sender: File,
    owner: File,
}

impl Locks {
    fn open(dir: &Path) -> io::Result<Self> {
        let mut create = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut create, 0o700);
        create.recursive(true).create(dir)?;
        let sender = lock_file(&dir.join("sender.lock"))?;
        let owner = lock_file(&dir.join("desktop.lock"))?;
        Ok(Self { sender, owner })
    }

    fn connect(self, dir: &Path, request: &Request, timeout: Duration, queued: &mut Option<PathBuf>) -> io::Result<Route> {
        let Self { sender, owner } = self;
        let pending = dir.join("open.json");
        let started = Instant::now();
        let wait = || {
            if started.elapsed() >= timeout {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "The running Workspace did not respond. Try again when it is ready."));
            }
            std::thread::sleep(Duration::from_millis(25));
            Ok(())
        };
        while !claim(&sender)? {
            wait()?;
        }
        let start = |owner: File, pending: PathBuf| -> io::Result<Route> {
            // Only unacknowledged or already consumed publications expire here.
            // Do not remove accepted requests when an update starts a new owner.
            for stale in [pending.clone(), pending.with_file_name("received.json")] {
                if stale.try_exists()? {
                    fs::remove_file(stale)?;
                }
            }
            let starting = lock_file(&dir.join("starting.lock"))?;
            if !claim(&starting)? {
                return Err(io::Error::other("Another Workspace is still starting. Try again shortly."));
            }
            Ok(Route::Start(Some(Inbox {
                starting: Some(starting),
                _owner: owner,
                pending,
                queued: VecDeque::new(),
                waiting_creates: VecDeque::new(),
                ready: Arc::default(),
                stop: None,
            })))
        };
        if claim(&owner)? {
            return start(owner, pending);
        }
        let bytes = serde_json::to_vec(request)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Too many paths in one launch."));
        }
        let starting = lock_file(&dir.join("starting.lock"))?;
        if !claim(&starting)? {
            if started.elapsed() >= timeout {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "The launch expired before it could be queued."));
            }
            *queued = Some(enqueue(dir, &bytes)?);
            return Ok(Route::Delivered);
        }
        drop(starting);
        fsio::atomic_write(&pending, &bytes)?;
        while pending.try_exists()? {
            if claim(&owner)? {
                if !pending.try_exists()? {
                    return Ok(Route::Delivered);
                }
                return start(owner, pending);
            }
            if let Err(error) = wait() {
                // Only the process which successfully removes the request may act on it.
                match fs::remove_file(&pending) {
                    Ok(()) => return Err(error),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(Route::Delivered)
    }
}

impl Inbox {
    /// Check only a local filename off the UI thread. Idle editors don't need
    /// to repaint or reread their project folders to pick up a second launch.
    pub(crate) fn listen(&mut self, ctx: &eframe::egui::Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.stop = Some(tx);
        let (path, ready, ctx) = (self.pending.clone(), self.ready.clone(), ctx.clone());
        std::thread::spawn(move || {
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(Duration::from_millis(150)) {
                if path.is_file() {
                    ready.store(true, Ordering::Release);
                    ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);
                }
            }
        });
    }

    pub(crate) fn take(&mut self, ctx: &eframe::egui::Context, can_create: bool) -> io::Result<Option<Request>> {
        if self.starting.is_some() {
            // Never block a frame on another process. With sender.lock held
            // nobody can observe startup and publish after our snapshot.
            let sender = lock_file(&self.pending.with_file_name("sender.lock"))?;
            if !claim(&sender)? {
                ctx.request_repaint_after(Duration::from_millis(25));
                return Ok(None);
            }
            self.starting = None;
            self.queued = queue(self.pending.parent().expect("workspace directory"))?;
        }
        let waiting = if can_create { self.waiting_creates.pop_front() } else { None };
        if let Some(path) = waiting.or_else(|| self.queued.pop_front()) {
            if !self.queued.is_empty() || (can_create && !self.waiting_creates.is_empty()) {
                ctx.request_repaint();
            }
            return self.receive(path, can_create);
        }
        if self.waiting_creates.len() >= MAX_QUEUED {
            // Leave the live sender's request unacknowledged until there is room.
            return Ok(None);
        }
        if !self.ready.swap(false, Ordering::AcqRel) {
            return Ok(None);
        }
        // Claim this particular publication in one operation. A timeout or
        // another sender cannot replace the bytes between reading and removal.
        // If the importer is busy, make the acknowledgement itself durable.
        // A second Create must survive a restart during the first review.
        let claimed = if can_create {
            self.pending.with_file_name("received.json")
        } else {
            queue_position(self.pending.parent().expect("workspace directory"))?
        };
        match fs::rename(&self.pending, &claimed) {
            Ok(()) => self.receive(claimed, can_create),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn receive(&mut self, path: PathBuf, can_create: bool) -> io::Result<Option<Request>> {
        let bytes = fsio::read_confined(path.parent().expect("workspace directory"), &path, MAX_BYTES)?;
        let request = serde_json::from_slice(&bytes);
        if !can_create && matches!(request, Ok(Request::Create { .. })) {
            self.waiting_creates.push_back(path);
            return Ok(None);
        }
        fs::remove_file(path)?;
        Ok(Some(request?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_resolves_scripts_relative_paths_in_the_invoking_directory() {
        let request = |argv: &[&str]| {
            let args = super::super::args::parse_args(argv.iter().map(|s| s.to_string()), &[]).unwrap();
            Request::from_args(&args).unwrap()
        };
        let here = std::env::current_dir().unwrap();
        assert_eq!(request(&["A B.ltproj", "Other.ltproj"]), Request::Projects(vec![here.join("A B.ltproj"), here.join("Other.ltproj")]));
        assert_eq!(
            request(&["read.bin", "--new-project", "New.ltproj"]),
            Request::Create { bin: here.join("read.bin"), root: here.join("New.ltproj") }
        );
        assert_eq!(request(&["read.bin"]), Request::Binary(here.join("read.bin")));
        assert_eq!(request(&[]), Request::Workspace);
    }

    #[test]
    fn accepted_opens_survive_update_restart_in_order_and_are_consumed_once() {
        let dir = tempfile::tempdir().unwrap();
        let launch = |request: &Request| connect(dir.path(), request, Duration::from_secs(1)).unwrap();
        let Route::Start(Some(owner)) = launch(&Request::Workspace) else { panic!() };
        let first = Request::Binary("First binary.bin".into());
        let second = Request::Projects(vec!["A.ltproj".into(), "B.ltproj".into()]);
        let third = Request::Create { root: "C.ltproj".into(), bin: "source.bin".into() };
        assert!(matches!(launch(&first), Route::Delivered));
        assert!(matches!(launch(&second), Route::Delivered));
        drop(owner);
        let Route::Start(Some(mut replacement)) = launch(&Request::Workspace) else { panic!() };
        assert!(matches!(launch(&third), Route::Delivered));
        let ctx = eframe::egui::Context::default();
        for request in [&first, &second, &third] {
            assert_eq!(replacement.take(&ctx, true).unwrap().as_ref(), Some(request));
        }
        assert_eq!(replacement.take(&ctx, true).unwrap(), None);
        drop(replacement);
        let Route::Start(Some(mut next)) = launch(&Request::Workspace) else { panic!() };
        assert_eq!(next.take(&ctx, true).unwrap(), None);
    }

    #[test]
    fn busy_import_preserves_queued_and_live_creations_across_restart_without_blocking_opens() {
        let dir = tempfile::tempdir().unwrap();
        let launch = |request: &Request| connect(dir.path(), request, Duration::from_secs(1)).unwrap();
        let Route::Start(Some(mut owner)) = launch(&Request::Workspace) else { panic!() };
        let first = Request::Create { root: "First.ltproj".into(), bin: "one.bin".into() };
        let second = Request::Create { root: "Second.ltproj".into(), bin: "two.bin".into() };
        let open = Request::Binary("other.bin".into());
        assert!(matches!(launch(&first), Route::Delivered));
        assert!(matches!(launch(&open), Route::Delivered));
        let ctx = eframe::egui::Context::default();
        assert_eq!(owner.take(&ctx, false).unwrap(), None);
        assert_eq!(owner.take(&ctx, false).unwrap(), Some(open));
        // Once startup ends, senders publish to open.json and wait for its removal.
        fsio::atomic_write(&owner.pending, &serde_json::to_vec(&second).unwrap()).unwrap();
        owner.ready.store(true, Ordering::Release);
        assert_eq!(owner.take(&ctx, false).unwrap(), None);
        assert!(!owner.pending.exists());
        assert_eq!(queue(dir.path()).unwrap().len(), 2);
        drop(owner);
        let Route::Start(Some(mut replacement)) = launch(&Request::Workspace) else { panic!() };
        assert_eq!(replacement.take(&ctx, true).unwrap(), Some(first));
        assert_eq!(replacement.take(&ctx, false).unwrap(), None);
        assert_eq!(replacement.take(&ctx, true).unwrap(), Some(second));
        assert_eq!(replacement.take(&ctx, true).unwrap(), None);
        assert!(queue(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn becoming_ready_does_not_miss_an_in_flight_publication() {
        let dir = tempfile::tempdir().unwrap();
        let Route::Start(Some(mut owner)) = connect(dir.path(), &Request::Workspace, Duration::ZERO).unwrap() else { panic!() };
        let ctx = eframe::egui::Context::default();
        let sender = Locks::open(dir.path()).unwrap();
        assert!(claim(&sender.sender).unwrap());
        assert!(!claim(&sender.owner).unwrap());
        // The sender saw startup just before the first Workspace frame.
        assert!(!claim(&lock_file(&dir.path().join("starting.lock")).unwrap()).unwrap());
        assert_eq!(owner.take(&ctx, true).unwrap(), None);
        let request = Request::Binary("Last.bin".into());
        enqueue(dir.path(), &serde_json::to_vec(&request).unwrap()).unwrap();
        drop(sender);
        assert_eq!(owner.take(&ctx, true).unwrap(), Some(request));
        assert!(owner.starting.is_none());
        // A stalled, already running UI still requires a real acknowledgement.
        assert!(matches!(connect(dir.path(), &Request::Workspace, Duration::ZERO), Err(e) if e.kind() == io::ErrorKind::TimedOut));
        assert!(!owner.pending.exists());
    }

    #[test]
    fn startup_queue_refuses_overflow_and_reports_bad_entries_without_losing_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let launch = |request: &Request| connect(dir.path(), request, Duration::from_secs(1));
        let Route::Start(Some(mut owner)) = launch(&Request::Workspace).unwrap() else { panic!() };
        let huge = Request::Binary("x".repeat(MAX_BYTES as usize).into());
        assert!(matches!(launch(&huge), Err(e) if e.kind() == io::ErrorKind::InvalidInput));
        assert!(queue(dir.path()).unwrap().is_empty());
        let bad = enqueue(dir.path(), b"malformed").unwrap();
        let good = Request::Binary("Good.bin".into());
        assert!(matches!(launch(&good), Ok(Route::Delivered)));
        for n in 3..=MAX_QUEUED {
            fs::write(dir.path().join(format!("queued-{n:020}.json")), br#""Workspace""#).unwrap();
        }
        assert!(launch(&Request::Workspace).is_err());
        let ctx = eframe::egui::Context::default();
        assert!(owner.take(&ctx, true).is_err());
        assert!(!bad.exists());
        assert_eq!(owner.take(&ctx, true).unwrap(), Some(good));
    }

    #[test]
    fn a_timed_out_or_interrupted_launch_is_not_replayed_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let launch = || connect(dir.path(), &Request::Workspace, Duration::ZERO);
        let Route::Start(Some(owner)) = launch().unwrap() else { panic!("expected first Workspace") };
        assert!(matches!(launch(), Err(e) if e.kind() == io::ErrorKind::TimedOut));
        assert!(!owner.pending.exists());
        fs::write(&owner.pending, b"interrupted launch").unwrap();
        drop(owner);
        let Route::Start(Some(next)) = launch().unwrap() else { panic!("lock still held") };
        assert!(!next.pending.exists());
    }
}
