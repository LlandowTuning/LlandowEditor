//! Work that needs an online service, kept until it can be sent
//! (SPEC3 ONL-41).
//!
//! An identification that could not run, because the editor was offline,
//! locked or the service was down, is written here and sent again once the
//! gate is open. The list is a small JSON file in the user's app data, so it
//! survives a restart. It never holds file bytes: each entry names the project
//! folder, the target (the first import or one version) and the SHA-256 and
//! length, and the bytes are read from the project when the entry is sent.
//!
//! Rules:
//! - The same bytes for multiple targets of a project element share a request.
//!   Distinct project folders keep independent requests, even for copied projects.
//! - A successful answer stays pending until the caller confirms delivery.
//!   Failed local writes retry from memory. After a restart the saved request
//!   can be sent again without having stored an answer or image bytes.
//! - Nothing is sent unless the caller says the gate is open. The gate already
//!   refuses hosted calls while locked; the queue does not even try.
//! - Each attempt is a new lookup with fresh idempotency keys, as the gateway
//!   asks. A lost upload reply inside one
//!   attempt is retried with the same key by the service client.
//! - A failed attempt waits before the next: 5 s doubling to 5 min, with
//!   jitter (ONL-42). When the gate opens again the wait is cleared, so queued
//!   work goes out on reconnect.
//! - One queue worker sends requests. An already-running lookup from
//!   the new-project dialog can hand its receiver to the queue.
//!
//! KP conversion is not queued: it is started by the user, its result is a
//! preview the user must accept, and a stale preview is worse than asking
//! again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use le_core::limits::MAX_SMALL_FILE_BYTES;
use le_core::project::fsio::read_bounded;
use le_core::userfile;
use serde::{Deserialize, Serialize};

use crate::Services;
use crate::identify::Outcome;
use crate::input::{MAX_INPUT_BYTES, valid_element_id};

/// The file name in the app data folder.
pub const FILE_NAME: &str = "pending-work.json";
/// The format number of the per-user `pending-work.json`. Its own number, not
/// the project's. Only this exact number is read: a file with any other
/// (older, newer or none) is not read: the queue starts empty, and before the
/// file is first replaced it is copied beside itself as
/// `pending-work.json.unreadable-<hash>.bak` or
/// `pending-work.json.newer-<n>.bak` (`le_core::userfile`). A bump means:
/// accept the old number here if waiting work should survive the upgrade, and
/// update `docs/PROJECT-FORMAT.md` ("Format versions").
const SCHEMA_VERSION: u32 = 1;
const FIRST_WAIT: Duration = Duration::from_secs(5);
const LONGEST_WAIT: Duration = Duration::from_secs(5 * 60);

/// What an entry asks the service to do.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Identify,
}

/// Where the answer goes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Target {
    /// The project's first import (`identity.json`).
    Project,
    /// One version, imported from a file.
    Version {
        #[serde(rename = "versionId")]
        version_id: String,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub kind: Kind,
    pub project_id: String,
    pub project_root: PathBuf,
    pub element_id: String,
    pub sha256: String,
    pub length: u64,
    pub targets: Vec<Target>,
    /// Unix seconds.
    pub queued_at: u64,
    #[serde(default)]
    pub attempts: u32,
    /// Why the last attempt did not finish, for the user.
    #[serde(default)]
    pub last_error: Option<String>,
}

impl Entry {
    /// A copied project can have the same project ID and image as its source.
    /// Never combine the two destinations in one delivery.
    pub fn key(&self) -> String {
        format!("{}/{}/{}/{}/{:?}", self.project_id, self.element_id, self.length, self.sha256, self.project_root)
    }
}

/// What to add.
#[derive(Clone, Debug)]
pub struct Request {
    pub project_id: String,
    pub project_root: PathBuf,
    pub element_id: String,
    pub sha256: String,
    pub length: u64,
    pub target: Target,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Added {
    New,
    /// Same project and bytes as a queued entry: the target joined it.
    Joined,
    /// Already queued for this target: nothing changed.
    Duplicate,
    /// Not a valid request (bad hash, element or length).
    Refused,
}

/// The bytes for an entry, read from the project when it is sent.
pub enum Load {
    Bytes(Vec<u8>),
    /// The project, version or bytes no longer exist: drop the entry.
    Gone(String),
    /// Cannot be read just now: try again later.
    Later(String),
}

/// What [`Queue::pump`] needs to send work.
#[derive(Clone)]
pub struct Runner {
    /// The online services; only `identify` is called.
    pub service: Services,
    /// Called on the worker thread.
    pub load: Arc<dyn Fn(&Entry) -> Load + Send + Sync>,
    /// Called when an answer is ready, to wake the window.
    pub wake: Arc<dyn Fn() + Send + Sync>,
}

/// A finished lookup. Confirm delivery of a successful result with
/// [Queue::acknowledge]. A permanently invalid source has already left the queue.
#[derive(Debug)]
pub struct Finished {
    pub entry: Entry,
    pub result: Result<Outcome, String>,
}

enum Answer {
    Done(Outcome),
    Gone(String),
    Later(String),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    schema_version: u32,
    entries: Vec<Entry>,
}

pub struct Queue {
    path: Option<PathBuf>,
    entries: Vec<Entry>,
    /// Per key: not before, and failures since the gate last opened.
    wait: HashMap<String, (Instant, u32)>,
    running: Option<(String, Receiver<Answer>)>,
    /// None while the caller holds the answer. Some after a failed write.
    /// Only the request is stored on disk.
    deliveries: HashMap<String, Option<Outcome>>,
    /// Lookups already started in a new-project dialog before its project existed.
    adopted: HashMap<String, Receiver<Outcome>>,
    was_open: bool,
    problem: Option<String>,
    /// The time retry waits are measured against, when a test sets it.
    #[cfg(test)]
    clock: Option<Instant>,
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// 5 s, 10 s, 20 s … up to 5 min, each ±20 %.
fn backoff(failures: u32) -> Duration {
    let base = FIRST_WAIT.saturating_mul(1u32 << failures.saturating_sub(1).min(10)).min(LONGEST_WAIT);
    base.mul_f64(0.8 + 0.4 * rand::random::<f64>())
}

impl Queue {
    /// A queue kept only in memory (no app data folder).
    pub fn in_memory() -> Self {
        Self {
            path: None,
            entries: Vec::new(),
            wait: HashMap::new(),
            running: None,
            deliveries: HashMap::new(),
            adopted: HashMap::new(),
            was_open: false,
            problem: None,
            #[cfg(test)]
            clock: None,
        }
    }

    /// The time retry waits are measured against.
    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(now) = self.clock {
            return now;
        }
        Instant::now()
    }

    /// Read the queue from `path`. A missing file is an empty queue. A damaged
    /// one is left where it is until the next save, which copies it aside first
    /// (see `SCHEMA_VERSION`), and the queue starts empty. A file that cannot be
    /// read at all gives a queue kept only in memory, so it is never replaced.
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut q = Self::in_memory();
        let Some(path) = path else { return q };
        match read_bounded(&path, MAX_SMALL_FILE_BYTES) {
            Ok(bytes) => match readable(&bytes) {
                Some(file) => q.entries = file.entries,
                None => {
                    let copy = match userfile::newer_than(&bytes, SCHEMA_VERSION) {
                        Some(found) => userfile::backup_path(&path, found),
                        None => userfile::unreadable_path(&path, &bytes),
                    };
                    q.problem = Some(format!(
                        "the list of waiting work could not be read; before it is replaced it is copied to {}",
                        copy.display()
                    ));
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                // Saving over a file that was not seen would lose what it holds.
                q.problem = Some(format!("the list of waiting work could not be read, so new work is not saved: {e}"));
                return q;
            }
        }
        q.entries.retain(|e| valid(&e.sha256, &e.element_id, e.length) && !e.targets.is_empty());
        q.path = Some(path);
        q
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Everything waiting, oldest first.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn for_project<'a>(&'a self, project_id: &'a str) -> impl Iterator<Item = &'a Entry> + 'a {
        self.entries.iter().filter(move |e| e.project_id == project_id)
    }

    /// Is `target` of this project waiting (or being sent)?
    pub fn is_waiting(&self, project_id: &str, target: &Target) -> bool {
        self.for_project(project_id).any(|e| e.targets.contains(target))
    }

    /// The entry being sent now.
    pub fn running(&self) -> Option<&str> {
        self.running.as_ref().map(|(k, _)| k.as_str())
    }

    /// The regular queue worker or a lookup adopted from a new-project dialog.
    pub fn is_sending(&self, key: &str) -> bool {
        self.running() == Some(key) || self.adopted.contains_key(key)
    }

    /// The last problem reading or writing the queue file.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub fn add(&mut self, r: Request) -> Added {
        self.enqueue(r, None)
    }

    /// Persist a request whose lookup started before the new project existed.
    /// This transfers its reply channel without making another service call.
    pub fn adopt(&mut self, r: Request, rx: Receiver<Outcome>) -> Added {
        self.enqueue(r, Some(rx))
    }

    fn enqueue(&mut self, r: Request, rx: Option<Receiver<Outcome>>) -> Added {
        let sha = r.sha256.to_ascii_lowercase();
        if !valid(&sha, &r.element_id, r.length) {
            return Added::Refused;
        }
        let (added, entry) = if let Some(e) = self.entries.iter_mut().find(|e| {
            e.project_id == r.project_id
                && e.project_root == r.project_root
                && e.element_id == r.element_id
                && e.sha256 == sha
                && e.length == r.length
                && e.kind == Kind::Identify
        }) {
            if e.targets.contains(&r.target) {
                (Added::Duplicate, &*e)
            } else {
                e.targets.push(r.target);
                (Added::Joined, &*e)
            }
        } else {
            self.entries.push(Entry {
                kind: Kind::Identify,
                project_id: r.project_id,
                project_root: r.project_root,
                element_id: r.element_id,
                sha256: sha,
                length: r.length,
                targets: vec![r.target],
                queued_at: unix_now(),
                attempts: 0,
                last_error: None,
            });
            (Added::New, self.entries.last().expect("just added"))
        };
        if let Some(rx) = rx {
            let key = entry.key();
            if !self.is_sending(&key) && !self.deliveries.contains_key(&key) {
                self.wait.remove(&key);
                self.adopted.insert(key, rx);
            }
        }
        if added != Added::Duplicate {
            self.save();
        }
        added
    }

    /// Remove an entry (ONL-41: queued items can be cancelled). One already
    /// being sent finishes on the server, but its answer is thrown away.
    pub fn cancel(&mut self, key: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.key() != key);
        self.wait.remove(key);
        self.deliveries.remove(key);
        self.adopted.remove(key);
        if self.running() == Some(key) {
            // A later add of the same key must not accept the cancelled reply.
            self.running = None;
        }
        let removed = self.entries.len() != before;
        if removed {
            self.save();
        }
        removed
    }

    /// Send waiting entries at the next pump instead of after their wait.
    pub fn retry_now(&mut self) {
        self.wait.clear();
    }

    /// The worker wakes the application on completion. Retry deadlines also
    /// need a wakeup when the user leaves the window idle.
    pub fn next_wake(&self, open: bool) -> Option<Duration> {
        if self.deliveries.is_empty() && (!open || self.running.is_some()) {
            return None;
        }
        let now = self.now();
        self.entries
            .iter()
            .filter_map(|e| {
                let key = e.key();
                match self.deliveries.get(&key) {
                    Some(None) => return None,
                    None if !open || self.running.is_some() || self.adopted.contains_key(&key) => return None,
                    _ => {}
                }
                Some(self.wait.get(&key).map_or(Duration::ZERO, |(at, _)| at.saturating_duration_since(now)))
            })
            .min()
    }

    /// Collect a finished lookup, retry a local delivery, or start the next
    /// due lookup. Successful replies stay pending until acknowledged.
    pub fn pump(&mut self, open: bool, runner: Option<&Runner>) -> Vec<Finished> {
        let mut out = Vec::new();
        if open && !self.was_open {
            // Reconnected or unlocked: queued work goes now (ONL-41).
            self.wait.clear();
        }
        self.was_open = open;

        if let Some((key, rx)) = &self.running {
            let answer = match rx.try_recv() {
                Ok(a) => Some(a),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Answer::Later("the identification thread stopped".into())),
            };
            if let Some(answer) = answer {
                let key = key.clone();
                self.running = None;
                if let Some(f) = self.settle(&key, answer) {
                    out.push(f);
                }
            }
        }

        let mut replies = Vec::new();
        self.adopted.retain(|key, rx| {
            let answer = match rx.try_recv() {
                Ok(o) => Answer::Done(o),
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => Answer::Later("the identification thread stopped".into()),
            };
            replies.push((key.clone(), answer));
            false
        });
        for (key, answer) in replies {
            if let Some(finished) = self.settle(&key, answer) {
                out.push(finished);
            }
        }
        let now = self.now();
        let due = |key: &str| self.wait.get(key).is_none_or(|(at, _)| *at <= now);
        for (key, answer) in &mut self.deliveries {
            if due(key)
                && let Some(outcome) = answer.take()
            {
                if let Some(entry) = self.entries.iter().find(|e| e.key() == *key) {
                    out.push(Finished { entry: entry.clone(), result: Ok(outcome) });
                }
                break;
            }
        }
        if !open || self.running.is_some() || !out.is_empty() {
            return out;
        }
        let Some(runner) = runner else { return out };
        let Some(entry) = self
            .entries
            .iter()
            .find(|e| {
                let key = e.key();
                due(&key) && !self.deliveries.contains_key(&key) && !self.adopted.contains_key(&key)
            })
            .cloned()
        else {
            return out;
        };
        let (tx, rx) = mpsc::channel();
        let runner = runner.clone();
        let key = entry.key();
        let spawned = std::thread::Builder::new().name("lt-pending-work".into()).spawn(move || {
            let answer = match (runner.load)(&entry) {
                Load::Bytes(bytes) if bytes.len() as u64 != entry.length || sha256_hex(&bytes) != entry.sha256 => {
                    Answer::Gone("the bytes on disk no longer match".into())
                }
                Load::Bytes(bytes) => Answer::Done(runner.service.identify(&entry.element_id, &bytes)),
                Load::Gone(why) => Answer::Gone(why),
                Load::Later(why) => Answer::Later(why),
            };
            let _ = tx.send(answer);
            (runner.wake)();
        });
        match spawned {
            Ok(_) => self.running = Some((key, rx)),
            Err(e) => self.failed(&key, format!("could not start a worker thread: {e}")),
        }
        out
    }

    /// Wait for the entry in flight, if any, and collect it. For tests and
    /// for a clean exit.
    pub fn wait_for_running(&mut self, timeout: Duration) -> Vec<Finished> {
        let Some((key, rx)) = self.running.take() else { return Vec::new() };
        let answer = rx.recv_timeout(timeout).unwrap_or_else(|_| Answer::Later("timed out".into()));
        self.settle(&key, answer).into_iter().collect()
    }

    fn failed(&mut self, key: &str, why: String) {
        let now = self.now();
        let Some(entry) = self.entries.iter_mut().find(|e| e.key() == key) else { return };
        let failures = self.wait.get(key).map_or(1, |(_, n)| n.saturating_add(1));
        self.wait.insert(key.to_owned(), (now + backoff(failures), failures));
        entry.attempts = entry.attempts.saturating_add(1);
        entry.last_error = Some(why);
        self.save();
    }

    fn settle(&mut self, key: &str, answer: Answer) -> Option<Finished> {
        let i = self.entries.iter().position(|e| e.key() == key)?; // cancelled meanwhile
        match answer {
            Answer::Done(Outcome::Unavailable { detail: why }) | Answer::Later(why) => {
                self.failed(key, why);
                None
            }
            Answer::Done(outcome) => {
                self.deliveries.insert(key.to_owned(), None);
                Some(Finished { entry: self.entries[i].clone(), result: Ok(outcome) })
            }
            Answer::Gone(why) => {
                let entry = self.entries.remove(i);
                self.wait.remove(key);
                self.save();
                Some(Finished { entry, result: Err(why) })
            }
        }
    }

    /// Complete a delivery. Keep failed targets (and any added since the
    /// lookup finished), without resending the bytes for a local save error.
    pub fn acknowledge(&mut self, finished: Finished, retry: Option<(&[Target], &str)>) {
        let Ok(outcome) = finished.result else { return };
        let key = finished.entry.key();
        if !matches!(self.deliveries.get(&key), Some(None)) {
            return;
        }
        let Some(i) = self.entries.iter().position(|e| e.key() == key) else { return };
        self.entries[i].targets.retain(|t| !finished.entry.targets.contains(t) || retry.is_some_and(|(targets, _)| targets.contains(t)));
        if self.entries[i].targets.is_empty() {
            self.entries.remove(i);
            self.wait.remove(&key);
            self.deliveries.remove(&key);
        } else {
            self.deliveries.insert(key.clone(), Some(outcome));
            if let Some((_, why)) = retry {
                self.failed(&key, why.to_owned());
                return;
            }
            self.wait.remove(&key);
        }
        self.save();
    }

    fn save(&mut self) {
        let Some(path) = &self.path else { return };
        let file = File { schema_version: SCHEMA_VERSION, entries: self.entries.clone() };
        let result = (|| -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            userfile::before_overwrite_checked(path, SCHEMA_VERSION, |b| readable(b).is_some())?;
            let mut bytes = serde_json::to_vec_pretty(&file).map_err(std::io::Error::other)?;
            bytes.push(b'\n');
            le_core::project::fsio::atomic_write(path, &bytes)
        })();
        self.problem = result.err().map(|e| format!("the list of waiting work could not be saved: {e}"));
    }
}

/// The queue file in `bytes`, if it is one this build reads.
fn readable(bytes: &[u8]) -> Option<File> {
    serde_json::from_slice::<File>(bytes).ok().filter(|f| f.schema_version == SCHEMA_VERSION)
}

fn valid(sha: &str, element_id: &str, length: u64) -> bool {
    sha.len() == 64
        && sha.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        && valid_element_id(element_id)
        && (1..=MAX_INPUT_BYTES).contains(&length)
}

use le_core::project::fsio::sha256_hex;

#[cfg(test)]
mod tests;
