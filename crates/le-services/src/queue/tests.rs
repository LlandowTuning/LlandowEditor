use super::*;
use crate::OnlineServices;
use serde_json::json;
use std::sync::Mutex;

/// Answers `identify` from a list (taken from the end), counting calls.
struct Fake {
    answers: Mutex<Vec<Outcome>>,
    calls: Mutex<usize>,
}

impl OnlineServices for Fake {
    fn identify(&self, _: &str, _: &[u8]) -> Outcome {
        *self.calls.lock().unwrap() += 1;
        self.answers.lock().unwrap().pop().unwrap_or(Outcome::Unknown { raw: json!({ "status": "unknown" }) })
    }
    fn lookup_vin(&self, _: &str) -> crate::vin::VinLookup {
        crate::vin::VinLookup::Unavailable { detail: "not used here".into() }
    }
    fn convert(&self, _: crate::capabilities::Format, _: &str, _: &str, _: u64, _: &[u8]) -> Result<crate::conversion::Converted, String> {
        Err("not used here".into())
    }
    fn cached_capabilities(&self) -> Option<crate::capabilities::Capabilities> {
        None
    }
    fn translate(&self, _: &str, _: &str, _: &[String]) -> Result<Vec<String>, String> {
        Err("not used here".into())
    }
    fn send_feedback(&self, _: &crate::feedback::Report) -> crate::feedback::Delivery {
        crate::feedback::Delivery::Later { detail: "not used here".into() }
    }
}

fn runner(fake: Arc<Fake>, bytes: Vec<u8>) -> Runner {
    Runner { service: fake, load: Arc::new(move |_| Load::Bytes(bytes.clone())), wake: Arc::new(|| {}) }
}

fn request(bytes: &[u8], target: Target) -> Request {
    Request {
        project_id: "p1".into(),
        project_root: "C:/x.ltproj".into(),
        element_id: "flash".into(),
        sha256: sha256_hex(bytes),
        length: bytes.len() as u64,
        target,
    }
}

/// The contents of every file in the queue's folder.
fn files_beside(path: &Path) -> Vec<Vec<u8>> {
    std::fs::read_dir(path.parent().unwrap()).unwrap().map(|e| std::fs::read(e.unwrap().path()).unwrap_or_default()).collect()
}

fn temp_file() -> PathBuf {
    // A counter: two tests can read the same time from the clock.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("lt-queue-unit-{}-{t}-{n}", std::process::id())).join(FILE_NAME)
}

/// The longest a lookup is waited for. Only a broken queue takes this long.
const PATIENCE: Duration = Duration::from_secs(120);

#[test]
fn duplicates_are_dropped_and_a_version_with_the_same_bytes_joins() {
    let mut q = Queue::in_memory();
    assert_eq!(q.add(request(b"abc", Target::Project)), Added::New);
    assert_eq!(q.add(request(b"abc", Target::Project)), Added::Duplicate);
    assert_eq!(q.add(request(b"abc", Target::Version { version_id: "v2".into() })), Added::Joined);
    assert_eq!(q.add(request(b"abc", Target::Version { version_id: "v2".into() })), Added::Duplicate);
    assert_eq!(q.entries().len(), 1);
    assert_eq!(q.entries()[0].targets.len(), 2);
    assert_eq!(q.add(request(b"other", Target::Version { version_id: "v3".into() })), Added::New);
    assert_eq!(q.entries().len(), 2);
    let mut bad = request(b"abc", Target::Project);
    bad.sha256 = "xyz".into();
    assert_eq!(q.add(bad), Added::Refused);
}

#[test]
fn nothing_is_sent_while_closed_and_a_failure_waits() {
    let fake = Arc::new(Fake { answers: Mutex::new(vec![Outcome::Unavailable { detail: "down".into() }]), calls: Mutex::new(0) });
    let r = runner(fake.clone(), b"abc".to_vec());
    let mut q = Queue::in_memory();
    q.clock = Some(Instant::now());
    q.add(request(b"abc", Target::Project));
    assert!(q.pump(false, Some(&r)).is_empty());
    assert!(q.running().is_none());
    assert_eq!(*fake.calls.lock().unwrap(), 0);

    q.pump(true, Some(&r));
    assert!(q.wait_for_running(PATIENCE).is_empty(), "unavailable stays queued");
    assert_eq!(q.entries()[0].attempts, 1);
    assert_eq!(q.entries()[0].last_error.as_deref(), Some("down"));
    q.pump(true, Some(&r));
    assert!(q.running().is_none(), "waits before the next attempt");
    q.retry_now();
    q.pump(true, Some(&r));
    let done = q.wait_for_running(PATIENCE);
    assert_eq!(done.len(), 1);
    assert!(matches!(done[0].result, Ok(Outcome::Unknown { .. })));
    assert_eq!(q.entries().len(), 1, "pending until local delivery");
    q.acknowledge(done.into_iter().next().unwrap(), None);
    assert!(q.entries().is_empty());
}

#[test]
fn successful_lookup_survives_restart_until_all_targets_are_saved() {
    let path = temp_file();
    let mut q = Queue::load(Some(path.clone()));
    // Time stands still, so a slow save cannot use up the retry wait.
    q.clock = Some(Instant::now());
    let fake = Arc::new(Fake { answers: Mutex::new(vec![]), calls: Mutex::new(0) });
    let r = runner(fake.clone(), b"abc".to_vec());
    let v = Target::Version { version_id: "v2".into() };
    q.add(request(b"abc", Target::Project));
    q.add(request(b"abc", v.clone()));
    q.pump(true, Some(&r));
    let found = q.wait_for_running(PATIENCE).pop().unwrap();
    assert_eq!(Queue::load(Some(path.clone())).entries(), q.entries());
    assert!(q.pump(true, Some(&r)).is_empty());
    assert!(q.running().is_none(), "do not send again before acknowledgement");
    q.acknowledge(found, Some((std::slice::from_ref(&v), "version file busy")));
    let persisted = Queue::load(Some(path.clone()));
    assert_eq!(persisted.entries()[0].targets.as_slice(), std::slice::from_ref(&v));
    assert_eq!(persisted.entries()[0].last_error.as_deref(), Some("version file busy"));
    assert!(q.pump(true, Some(&r)).is_empty());
    assert!(q.running().is_none());
    assert!(q.next_wake(false).is_some_and(|after| !after.is_zero()));
    q.retry_now();
    let retry = q.pump(false, None).pop().expect("saving a received answer needs no online service");
    assert_eq!(retry.entry.targets, [v]);
    assert_eq!(*fake.calls.lock().unwrap(), 1);
    q.acknowledge(retry, None);
    assert!(q.entries().is_empty());
    assert!(Queue::load(Some(path.clone())).entries().is_empty());
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_dialog_lookup_is_adopted_without_resending_and_stays_cancellable() {
    let mut q = Queue::in_memory();
    let fake = Arc::new(Fake { answers: Mutex::new(vec![]), calls: Mutex::new(0) });
    let r = runner(fake.clone(), b"abc".to_vec());
    let (tx, rx) = mpsc::channel();
    assert_eq!(q.adopt(request(b"abc", Target::Project), rx), Added::New);
    let key = q.entries()[0].key();
    assert!(q.is_sending(&key));
    assert!(q.pump(true, Some(&r)).is_empty());
    assert!(q.running().is_none());
    assert_eq!(q.next_wake(true), None);
    tx.send(Outcome::Unknown { raw: json!({"status": "unknown"}) }).unwrap();
    let found = q.pump(true, Some(&r)).pop().unwrap();
    assert!(!q.is_sending(&key));
    assert_eq!(*fake.calls.lock().unwrap(), 0);
    q.acknowledge(found, Some((&[Target::Project], "busy")));
    assert!(q.cancel(&key));
    q.retry_now();
    assert!(q.pump(true, Some(&r)).is_empty());
    assert!(q.entries().is_empty());
    let (tx, rx) = mpsc::channel();
    q.adopt(request(b"abc", Target::Project), rx);
    assert!(q.cancel(&key));
    assert!(tx.send(Outcome::Unavailable { detail: "cancelled".into() }).is_err());
}

#[test]
fn lost_dialog_lookup_retries_only_when_online() {
    let mut q = Queue::in_memory();
    let fake = Arc::new(Fake { answers: Mutex::new(vec![]), calls: Mutex::new(0) });
    let r = runner(fake.clone(), b"abc".to_vec());
    let (tx, rx) = mpsc::channel();
    q.adopt(request(b"abc", Target::Project), rx);
    drop(tx);
    assert!(q.pump(false, Some(&r)).is_empty());
    assert!(q.entries()[0].last_error.is_some());
    assert_eq!(q.next_wake(false), None);
    assert_eq!(*fake.calls.lock().unwrap(), 0);
    q.pump(true, Some(&r));
    let answer = q.wait_for_running(PATIENCE).pop().unwrap();
    q.acknowledge(answer, None);
    assert_eq!(*fake.calls.lock().unwrap(), 1);
    assert!(q.entries().is_empty());
}

#[test]
fn copied_projects_and_distinct_elements_do_not_share_delivery_or_cancellation() {
    let mut q = Queue::in_memory();
    q.add(request(b"abc", Target::Project));
    let mut copy = request(b"abc", Target::Project);
    copy.project_root = "C:/copy.ltproj".into();
    assert_eq!(q.add(copy), Added::New);
    let mut other = request(b"abc", Target::Project);
    other.element_id = "eeprom".into();
    assert_eq!(q.add(other), Added::New);
    let key = q.entries()[0].key();
    assert!(q.cancel(&key));
    assert_eq!(q.entries().len(), 2);
}

#[test]
fn changed_bytes_drop_the_entry() {
    let fake = Arc::new(Fake { answers: Mutex::new(vec![]), calls: Mutex::new(0) });
    let r = runner(fake.clone(), b"changed".to_vec());
    let mut q = Queue::in_memory();
    q.add(request(b"abc", Target::Project));
    q.pump(true, Some(&r));
    let done = q.wait_for_running(PATIENCE);
    assert!(done[0].result.is_err());
    assert_eq!(*fake.calls.lock().unwrap(), 0, "nothing sent for bytes that are not the queued ones");
}

#[test]
fn the_file_survives_a_restart() {
    let path = temp_file();
    {
        let mut q = Queue::load(Some(path.clone()));
        q.add(request(b"abc", Target::Project));
        q.add(request(b"abc", Target::Version { version_id: "v2".into() }));
        assert!(q.problem().is_none(), "{:?}", q.problem());
    }
    let q = Queue::load(Some(path.clone()));
    assert_eq!(q.entries().len(), 1);
    assert_eq!(q.entries()[0].targets, vec![Target::Project, Target::Version { version_id: "v2".into() }]);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"versionId\": \"v2\"") && text.contains("\"projectId\": \"p1\""), "{text}");

    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn every_damaged_queue_file_is_kept_before_it_is_replaced() {
    let path = temp_file();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    for damage in [&b"not json"[..], b"other damage"] {
        std::fs::write(&path, damage).unwrap();
        let mut q = Queue::load(Some(path.clone()));
        assert!(q.entries().is_empty());
        assert!(q.problem().is_some());
        assert_eq!(std::fs::read(&path).unwrap(), damage, "loading moves nothing");
        q.add(request(b"abc", Target::Project));
        assert!(q.problem().is_none(), "{:?}", q.problem());
        assert_eq!(Queue::load(Some(path.clone())).entries().len(), 1);
    }
    let kept = files_beside(&path);
    assert!(kept.contains(&b"not json".to_vec()) && kept.contains(&b"other damage".to_vec()), "both copies are kept");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_queue_file_with_another_version_is_kept_whole() {
    for (label, version) in [("newer", Some(SCHEMA_VERSION + 1)), ("zero", Some(0)), ("none", None)] {
        let path = temp_file();
        {
            let mut q = Queue::load(Some(path.clone()));
            q.add(request(b"abc", Target::Project));
        }
        let mut value: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        match version {
            Some(v) => value["schemaVersion"] = v.into(),
            None => {
                value.as_object_mut().unwrap().remove("schemaVersion");
            }
        }
        let text = serde_json::to_vec_pretty(&value).unwrap();
        std::fs::write(&path, &text).unwrap();
        let mut q = Queue::load(Some(path.clone()));
        assert!(q.entries().is_empty(), "{label}");
        assert!(q.problem().is_some(), "{label}");
        q.add(request(b"other", Target::Project));
        assert!(files_beside(&path).contains(&text), "{label}: kept whole, not overwritten");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}

#[test]
fn a_queue_that_cannot_be_read_is_never_written() {
    // A folder where the file should be: reading it fails, but not with "not found".
    let path = temp_file();
    std::fs::create_dir_all(&path).unwrap();
    let mut q = Queue::load(Some(path.clone()));
    assert!(q.problem().is_some());
    assert_eq!(q.path(), None, "kept in memory only");
    assert_eq!(q.add(request(b"abc", Target::Project)), Added::New);
    assert!(q.problem().is_some_and(|p| p.contains("could not be read")), "{:?}", q.problem());
    assert!(path.is_dir());

    // A file too large to read is left exactly as it was.
    let path = temp_file();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut large = br#"{"schemaVersion":1,"entries":[]}"#.to_vec();
    large.resize(le_core::limits::MAX_SMALL_FILE_BYTES as usize + 1, b' ');
    std::fs::write(&path, &large).unwrap();
    let mut q = Queue::load(Some(path.clone()));
    q.add(request(b"abc", Target::Project));
    assert!(std::fs::read(&path).unwrap() == large, "not replaced");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn cancelling_removes_the_entry_and_its_late_answer() {
    let fake = Arc::new(Fake { answers: Mutex::new(vec![]), calls: Mutex::new(0) });
    let r = runner(fake, b"abc".to_vec());
    let mut q = Queue::in_memory();
    q.add(request(b"abc", Target::Project));
    let key = q.entries()[0].key();
    q.pump(true, Some(&r));
    assert!(q.cancel(&key));
    assert!(q.wait_for_running(PATIENCE).is_empty());
    assert!(q.entries().is_empty());
}
