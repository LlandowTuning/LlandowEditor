//! Crash reports and user feedback, including bug reports, problems and
//! feature requests sent to a feedback service.
//!
//! Every report is written to an [`Outbox`] on disk first and sent from
//! there, so nothing is lost when the service cannot be reached: a report
//! written offline, or by a crash, goes the next time the editor is open.
//! The report ID is the idempotency key, so a report sent twice (a lost
//! answer, two copies of the app) is filed once.
//!
//! A crash report is written by the panic hook into the *held* folder. It is
//! sent only after the user says so (or has said "always send"), because it
//! may hold file paths from this machine.
//!
//! Reports never contain project content: no binary, no map data. What is in
//! one is exactly what [`Report::preview`] shows the user before sending.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Longest summary, in characters.
pub const MAX_SUMMARY: usize = 200;
/// Longest description, in characters.
pub const MAX_DETAILS: usize = 16_000;
/// Longest backtrace kept in a crash report, in bytes.
pub const MAX_BACKTRACE: usize = 24_000;
/// Longest panic message kept, in bytes.
pub const MAX_MESSAGE: usize = 2_000;
/// Sent reports kept for the "Your reports" list.
const SENT_KEPT: usize = 50;

/// What the report is about. The wire names are in [`Kind::id`].
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Written by the app when it crashed.
    Crash,
    /// Something does not work as it should.
    Bug,
    /// Something is hard, slow or confusing, or the user is stuck.
    Problem,
    /// A new feature or a change to an existing one.
    Feature,
    /// Anything else: praise, a question, an idea.
    Other,
}

impl Kind {
    /// The kinds a user can choose. A crash report is only written by the app.
    pub const CHOOSABLE: [Kind; 4] = [Kind::Bug, Kind::Problem, Kind::Feature, Kind::Other];

    pub fn id(self) -> &'static str {
        match self {
            Kind::Crash => "crash",
            Kind::Bug => "bug",
            Kind::Problem => "problem",
            Kind::Feature => "feature",
            Kind::Other => "other",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Crash => "Crash",
            Kind::Bug => "Report a bug",
            Kind::Problem => "Report a problem",
            Kind::Feature => "Request a feature",
            Kind::Other => "Other feedback",
        }
    }
}

/// Where and why the app crashed, from the panic hook.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Crash {
    /// The panic message.
    pub message: String,
    /// `file:line:column` in our source, if the panic said.
    pub location: String,
    /// The thread's name, e.g. `main`.
    pub thread: String,
    pub backtrace: String,
    /// True when no panic was recorded: the app ended without closing
    /// normally (a hard fault, a forced kill or power loss).
    pub unclean_exit: bool,
}

/// One report, as stored in the outbox and as sent.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// Lowercase hyphenated UUID. Also the idempotency key.
    pub report_id: String,
    /// Added only when a report is approved for transmission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation_fingerprint: Option<String>,
    pub kind: Kind,
    pub summary: String,
    #[serde(default)]
    pub details: String,
    /// Unix seconds when the report was written.
    pub created_at: i64,
    pub client_build: String,
    /// `windows`, `macos` or `linux`, and the CPU architecture.
    pub os: String,
    pub arch: String,
    /// The user agrees to be contacted about it at their account's email address.
    #[serde(default)]
    pub contact_ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crash: Option<Crash>,
    /// Short facts the app adds: what was open, how long it had run. Names
    /// and values only, never project content.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context: Vec<(String, String)>,
}

impl Report {
    /// A new report of `kind` from this build, on this machine, now.
    pub fn new(kind: Kind, summary: &str, details: &str, client_build: &str) -> Self {
        Self {
            report_id: uuid::Uuid::new_v4().to_string(),
            installation_fingerprint: None,
            kind,
            summary: clip_chars(summary.trim(), MAX_SUMMARY),
            details: clip_chars(details.trim(), MAX_DETAILS),
            created_at: unix_now(),
            client_build: client_build.to_string(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            contact_ok: false,
            crash: None,
            context: Vec::new(),
        }
    }

    /// A crash report from a panic. Cheap and allocation-light enough for a panic hook.
    pub fn crash(client_build: &str, crash: Crash) -> Self {
        let summary = if crash.unclean_exit {
            "LlandowEditor closed unexpectedly".to_string()
        } else {
            let first = crash.message.lines().next().unwrap_or("").trim();
            format!("Crash: {}", if first.is_empty() { "no message" } else { first })
        };
        let crash =
            Crash { message: clip_bytes(&crash.message, MAX_MESSAGE), backtrace: clip_bytes(&crash.backtrace, MAX_BACKTRACE), ..crash };
        Self { crash: Some(crash), ..Self::new(Kind::Crash, &summary, "", client_build) }
    }

    /// The body sent to the gateway.
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// Everything that will be sent, as readable text for the user to check.
    pub fn preview(&self) -> String {
        let mut out = format!(
            "Report {}\nKind: {}\nBuild {} on {} ({})\nSummary: {}\n",
            self.report_id,
            self.kind.id(),
            self.client_build,
            self.os,
            self.arch,
            self.summary
        );
        if let Some(fp) = &self.installation_fingerprint {
            out.push_str(&format!("Reporting fingerprint {fp}\n"));
        }
        if !self.details.is_empty() {
            out.push_str(&format!("Details:\n{}\n", self.details));
        }
        out.push_str(&format!("Contact me about it: {}\n", if self.contact_ok { "yes" } else { "no" }));
        for (name, value) in &self.context {
            out.push_str(&format!("{name}: {value}\n"));
        }
        if let Some(c) = &self.crash {
            if c.unclean_exit {
                out.push_str("The app ended without closing normally; no error was recorded.\n");
            } else {
                out.push_str(&format!("Error: {}\nAt: {}\nThread: {}\n\n{}\n", c.message, c.location, c.thread, c.backtrace));
            }
        }
        out
    }

    fn valid(&self) -> bool {
        uuid::Uuid::parse_str(&self.report_id).is_ok_and(|u| u.hyphenated().to_string() == self.report_id)
    }
}

/// A report the service has filed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sent {
    pub report: Report,
    /// The service's reference for it, e.g. `LT-10423`, to quote when writing to us.
    pub reference: Option<String>,
    /// Unix seconds when it was filed.
    pub sent_at: i64,
}

/// What one attempt to send did.
#[derive(Debug, Clone, PartialEq)]
pub enum Delivery {
    /// Filed. The reference, if the service gave one.
    Filed { reference: Option<String> },
    /// Not now: no connection, no session, a server fault, or the service
    /// does not take reports yet. The report stays queued.
    Later { detail: String },
    /// The service refused this report for good (it is malformed or too
    /// large). It is set aside rather than retried forever.
    Refused { code: String },
}

/// A report's ID as a file name allows it: a hyphenated UUID, which has no
/// separator, dot or colon and is no device name.
fn is_report_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|u| u.hyphenated().to_string() == id)
}

/// The reports folder: `pending` waits to be sent, `held` waits for the
/// user's say (crash reports), `sent` keeps the last few filed, `refused`
/// keeps what the service would not take or an older editor left unsendable.
#[derive(Clone, Debug)]
pub struct Outbox {
    root: PathBuf,
}

impl Outbox {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn write(&self, folder: &str, id: &str, bytes: &[u8]) -> Result<(), String> {
        // The id becomes a file name: only a report's own (a hyphenated UUID).
        if !is_report_id(id) {
            return Err("the report has no valid ID".into());
        }
        let dir = self.dir(folder);
        fs::create_dir_all(&dir).map_err(|e| format!("cannot make the reports folder: {e}"))?;
        // Write then rename, so a crash leaves the old file or the new one.
        le_core::project::fsio::atomic_write(&dir.join(format!("{id}.json")), bytes).map_err(|e| format!("cannot save the report: {e}"))
    }

    fn read_all<T: for<'de> Deserialize<'de>>(&self, folder: &str) -> Vec<T> {
        let Ok(entries) = fs::read_dir(self.dir(folder)) else { return Vec::new() };
        entries
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| fs::read(e.path()).ok())
            .filter_map(|b| serde_json::from_slice(&b).ok())
            .collect()
    }

    fn remove(&self, folder: &str, id: &str) {
        if !is_report_id(id) {
            return;
        }
        let _ = fs::remove_file(self.dir(folder).join(format!("{id}.json")));
    }

    /// Queue a report to be sent.
    pub fn queue(&self, report: &Report) -> Result<(), String> {
        if !report.valid() {
            return Err("the report has no valid ID".into());
        }
        self.write("pending", &report.report_id, &serde_json::to_vec_pretty(report).map_err(|e| e.to_string())?)
    }

    /// Keep a crash report until the user decides. Safe to call from a panic hook.
    pub fn hold(&self, report: &Report) -> Result<(), String> {
        self.write("held", &report.report_id, &serde_json::to_vec_pretty(report).map_err(|e| e.to_string())?)
    }

    /// Move the queued reports that carry no reporting identifier to `refused`.
    /// The editor sends none without the one the user agrees to, so those an
    /// older editor queued would wait for ever. One that cannot be moved stays.
    pub fn set_aside_unidentified(&self) {
        for r in self.pending().into_iter().filter(|r| r.installation_fingerprint.is_none()) {
            let kept = serde_json::to_vec_pretty(&r).is_ok_and(|bytes| self.write("refused", &r.report_id, &bytes).is_ok());
            if kept {
                self.remove("pending", &r.report_id);
            }
        }
    }

    /// Reports waiting to be sent, oldest first.
    pub fn pending(&self) -> Vec<Report> {
        let mut v: Vec<Report> = self.read_all::<Report>("pending").into_iter().filter(Report::valid).collect();
        v.sort_by_key(|r| r.created_at);
        v
    }

    /// Crash reports waiting for the user's say, oldest first.
    pub fn held(&self) -> Vec<Report> {
        let mut v: Vec<Report> = self.read_all::<Report>("held").into_iter().filter(Report::valid).collect();
        v.sort_by_key(|r| r.created_at);
        v
    }

    /// The user said send: move a held report, as they edited it, to pending.
    pub fn release(&self, report: &Report) -> Result<(), String> {
        self.queue(report)?;
        self.remove("held", &report.report_id);
        Ok(())
    }

    /// The user said do not send.
    pub fn discard_held(&self, report_id: &str) {
        self.remove("held", report_id);
    }

    /// The service filed it: keep it in the sent list with its reference.
    pub fn filed(&self, report: &Report, reference: Option<String>) {
        let sent = Sent { report: report.clone(), reference, sent_at: unix_now() };
        if let Ok(bytes) = serde_json::to_vec_pretty(&sent) {
            let _ = self.write("sent", &report.report_id, &bytes);
        }
        self.remove("pending", &report.report_id);
        // Keep the newest few.
        let mut all = self.sent();
        if all.len() > SENT_KEPT {
            for old in all.split_off(SENT_KEPT) {
                self.remove("sent", &old.report.report_id);
            }
        }
    }

    /// The service refused it for good: set it aside, do not retry.
    pub fn refused(&self, report: &Report) {
        if let Ok(bytes) = serde_json::to_vec_pretty(report) {
            let _ = self.write("refused", &report.report_id, &bytes);
        }
        self.remove("pending", &report.report_id);
    }

    /// Reports filed, newest first.
    pub fn sent(&self) -> Vec<Sent> {
        let mut v: Vec<Sent> = self.read_all("sent");
        v.sort_by_key(|s| std::cmp::Reverse(s.sent_at));
        v
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

/// Send every pending report, oldest first, until one has to wait. Returns
/// how many were filed and the last reason one has to wait, if any.
pub fn send_pending(outbox: &Outbox, send: impl Fn(&Report) -> Delivery) -> (Vec<Sent>, Option<String>) {
    send_matching(outbox, |_| true, send)
}

/// Independent queues keep a signed-in report from holding up a public crash report.
pub fn send_matching(
    outbox: &Outbox,
    include: impl Fn(&Report) -> bool,
    send: impl Fn(&Report) -> Delivery,
) -> (Vec<Sent>, Option<String>) {
    let mut filed = Vec::new();
    for report in outbox.pending().into_iter().filter(include) {
        match send(&report) {
            Delivery::Filed { reference } => {
                outbox.filed(&report, reference.clone());
                filed.push(Sent { report, reference, sent_at: unix_now() });
            }
            Delivery::Refused { .. } => outbox.refused(&report),
            Delivery::Later { detail } => return (filed, Some(detail)),
        }
    }
    (filed, None)
}

/// Unix seconds now, by the local clock.
fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn clip_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn clip_bytes(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[… cut at {max} bytes]", &text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lt-feedback-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_report_without_an_identifier_can_be_queued_released_and_filed() {
        let outbox = Outbox::new(temp());
        let queued = Report::new(Kind::Feature, "Axis values", "", "0.1.0");
        outbox.queue(&queued).unwrap();
        let crash = Report::crash("0.1.0", Crash::default());
        outbox.hold(&crash).unwrap();
        assert_eq!(outbox.pending(), std::slice::from_ref(&queued));
        outbox.release(&outbox.held()[0]).unwrap();
        assert!(outbox.held().is_empty());
        let (filed, wait) = send_pending(&outbox, |_| Delivery::Filed { reference: None });
        assert_eq!((filed.len(), wait), (2, None));
        let _ = fs::remove_dir_all(outbox.root());
    }

    #[test]
    fn queued_reports_without_an_identifier_are_set_aside_once() {
        let outbox = Outbox::new(temp());
        let old = Report::new(Kind::Bug, "An earlier report", "", "0.1.0");
        let mut new = Report::new(Kind::Bug, "A new report", "", "0.1.0");
        new.installation_fingerprint = Some("c".repeat(64));
        outbox.queue(&old).unwrap();
        outbox.queue(&new).unwrap();
        for _ in 0..2 {
            outbox.set_aside_unidentified();
            assert_eq!(outbox.pending(), std::slice::from_ref(&new));
            assert_eq!(outbox.read_all::<Report>("refused"), std::slice::from_ref(&old), "kept, not deleted");
        }
        let _ = fs::remove_dir_all(outbox.root());
    }

    #[test]
    fn a_report_waits_in_the_outbox_until_it_is_filed() {
        let outbox = Outbox::new(temp());
        let a = Report::new(Kind::Bug, "  Grid jumps  ", "Steps…", "0.1.0");
        let mut b = Report::new(Kind::Feature, "Dark plot", "", "0.1.0");
        b.created_at = a.created_at + 1;
        outbox.queue(&a).unwrap();
        outbox.queue(&b).unwrap();
        assert_eq!(outbox.pending().iter().map(|r| r.summary.as_str()).collect::<Vec<_>>(), ["Grid jumps", "Dark plot"]);

        // Offline: nothing leaves the queue.
        let (filed, wait) = send_pending(&outbox, |_| Delivery::Later { detail: "offline".into() });
        assert!(filed.is_empty());
        assert_eq!(wait.as_deref(), Some("offline"));
        assert_eq!(outbox.pending().len(), 2);

        // Online: both go, oldest first, with their references kept.
        let (filed, wait) = send_pending(&outbox, |r| Delivery::Filed { reference: Some(format!("LT-{}", r.summary.len())) });
        assert_eq!(filed.len(), 2);
        assert!(wait.is_none());
        assert!(outbox.pending().is_empty());
        assert_eq!(outbox.sent().len(), 2);
        let _ = fs::remove_dir_all(outbox.root());
    }

    #[test]
    fn a_refused_report_is_set_aside_not_retried() {
        let outbox = Outbox::new(temp());
        outbox.queue(&Report::new(Kind::Other, "x", "", "0.1.0")).unwrap();
        send_pending(&outbox, |_| Delivery::Refused { code: "invalid_report".into() });
        assert!(outbox.pending().is_empty());
        assert!(outbox.sent().is_empty());
        assert_eq!(fs::read_dir(outbox.root().join("refused")).unwrap().count(), 1);
        let _ = fs::remove_dir_all(outbox.root());
    }

    #[test]
    fn a_crash_is_held_until_the_user_says_send() {
        let outbox = Outbox::new(temp());
        let crash = Report::crash(
            "0.1.0",
            Crash {
                message: "index out of range\nmore".into(),
                location: "grid.rs:10:5".into(),
                thread: "main".into(),
                backtrace: "x".repeat(MAX_BACKTRACE * 2),
                unclean_exit: false,
            },
        );
        assert_eq!(crash.summary, "Crash: index out of range");
        assert!(crash.crash.as_ref().unwrap().backtrace.len() < MAX_BACKTRACE + 64, "backtrace is cut");
        outbox.hold(&crash).unwrap();
        assert!(outbox.pending().is_empty(), "never sent without the user's say");
        let mut held = outbox.held();
        assert_eq!(held.len(), 1);
        held[0].details = "I was saving a version".into();
        outbox.release(&held[0]).unwrap();
        assert!(outbox.held().is_empty());
        assert_eq!(outbox.pending()[0].details, "I was saving a version");

        let other = Report::crash("0.1.0", Crash { unclean_exit: true, ..Default::default() });
        outbox.hold(&other).unwrap();
        outbox.discard_held(&other.report_id);
        assert!(outbox.held().is_empty());
        let _ = fs::remove_dir_all(outbox.root());
    }

    #[test]
    fn the_preview_shows_everything_that_is_sent() {
        let mut r = Report::new(Kind::Bug, "Plot blank", "It is blank", "1.2.3");
        r.context.push(("Window".into(), "2D view".into()));
        let p = r.preview();
        for part in ["Plot blank", "It is blank", "1.2.3", "Window: 2D view", &r.report_id] {
            assert!(p.contains(part), "{part}");
        }
        let wire: Value = serde_json::from_slice(&r.to_json()).unwrap();
        assert_eq!(wire["kind"], "bug");
        assert_eq!(wire["reportId"], r.report_id.as_str());
        assert!(wire.get("crash").is_none());
    }
}
