//! Crash capture and the feedback window.
//!
//! - A panic anywhere (any thread) is written to `crash.log` and kept as a
//!   crash report in the reports folder (`reports/held`).
//! - A crash the panic hook never sees (a hard fault, a forced kill) is
//!   caught at the next start: each running copy holds a locked marker file,
//!   and a marker nobody holds means that copy ended without closing.
//! - At the next start the user is asked whether to send what was kept,
//!   unless they chose "always send".
//! - Help > Feedback lets the user report a bug or a problem, request a
//!   feature or send anything else.
//!
//! Everything goes through [`le_services::feedback::Outbox`] and is sent while
//! the editor is open, so nothing is lost offline.

use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use eframe::egui;
use le_services::Services;
use le_services::feedback::{self, Crash, Kind, Outbox, Report, Sent};
use le_ui::dialog;

use crate::app::background::Background;
use crate::app::settings::Settings;
use crate::{chrome::icon, kit, theme::pal};

pub(crate) use crate::BUILD;
/// After a report has to wait, try again this often while the editor is open.
const RETRY_EVERY: Duration = Duration::from_secs(60);
/// The panic hook keeps at most this many unsent crash reports, so a panic
/// in a loop cannot fill the disk.
const MAX_HELD: usize = 10;

/// The reports folder in the settings folder.
pub fn outbox() -> Option<Outbox> {
    static OUTBOX: OnceLock<Option<Outbox>> = OnceLock::new();
    OUTBOX.get_or_init(|| crate::app::settings::service_data_dir().map(|d| Outbox::new(d.join("reports")))).clone()
}

/// Called by the panic hook: keep a crash report for the user to send.
/// Never panics (a panic in the hook aborts the process).
pub fn keep_crash(info: &std::panic::PanicHookInfo<'_>, backtrace: &str) {
    let Some(outbox) = outbox() else { return };
    if outbox.held().len() >= MAX_HELD {
        return;
    }
    let payload = info.payload();
    let message = payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic with no message".into());
    let crash = Crash {
        message,
        location: info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_default(),
        thread: std::thread::current().name().unwrap_or("unnamed").to_string(),
        backtrace: backtrace.to_string(),
        unclean_exit: false,
    };
    let _ = outbox.hold(&Report::crash(BUILD, crash));
}

/// This copy of the app is running. Held for the life of the window; a
/// clean exit drops it and removes the file. A file left behind that nobody
/// holds locked is a copy that ended without closing.
pub struct RunMarker {
    file: Option<File>,
    path: PathBuf,
}

impl RunMarker {
    /// Report any copy that ended without closing, then mark this one as running.
    pub fn start() -> Option<Self> {
        let outbox = outbox()?;
        let dir = outbox.root().join("running");
        fs::create_dir_all(&dir).ok()?;
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(file) = File::options().read(true).write(true).open(&path) else { continue };
                // Locked: that copy is still running.
                if file.try_lock().is_err() {
                    continue;
                }
                let started = fs::read_to_string(&path).unwrap_or_default();
                drop(file);
                let _ = fs::remove_file(&path);
                let mut report = Report::crash(BUILD, Crash { unclean_exit: true, ..Default::default() });
                if let Some(build) = started.lines().next().filter(|b| !b.is_empty() && b.len() <= 48) {
                    report.client_build = build.to_string();
                }
                if outbox.held().len() < MAX_HELD {
                    let _ = outbox.hold(&report);
                }
            }
        }
        let path = dir.join(format!("{}.lock", std::process::id()));
        let mut file = File::create(&path).ok()?;
        let _ = writeln!(file, "{BUILD}");
        let _ = file.flush();
        file.try_lock().ok()?;
        Some(Self { file: Some(file), path })
    }
}

impl Drop for RunMarker {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = fs::remove_file(&self.path);
    }
}

/// The feedback window, the crash prompt and the sender.
pub struct FeedbackUi {
    outbox: Option<Outbox>,
    // The feedback window.
    open: bool,
    kind: Kind,
    summary: String,
    details: String,
    contact_ok: bool,
    // The crash prompt: kept crash reports, oldest first.
    held: Vec<Report>,
    crash_note: String,
    always_send: bool,
    // Sending.
    waiting: usize,
    sending: Option<Background<(Vec<Sent>, Option<String>)>>,
    last_try: Option<Instant>,
    /// Why the last attempt stopped, while reports wait.
    wait_reason: Option<String>,
    /// The last report filed this run, to show its reference.
    last_filed: Option<Sent>,
    /// Shown in the window after Send.
    note: Option<String>,
}

/// Long previews and large text scroll independently of the send decision.
fn report_body(ui: &mut egui::Ui, width: f32, body: impl FnOnce(&mut egui::Ui)) {
    let area = ui.ctx().content_rect().size();
    ui.set_width((area.x - 52.).clamp(220., width));
    ui.spacing_mut().item_spacing.y = 7.;
    let reserve = if area.x < 420. || ui.text_style_height(&egui::TextStyle::Button) > 24. { 202. } else { 164. };
    let height = (area.y - reserve).max(64.);
    egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(height).min_scrolled_height(height).show(ui, body);
}

fn preview(ui: &mut egui::Ui, text: impl FnOnce() -> String) {
    egui::CollapsingHeader::new("What will be sent").show(ui, |ui| {
        let mut text = text();
        egui::ScrollArea::vertical().id_salt("report-preview").max_height(200.).show(ui, |ui| {
            ui.add(egui::TextEdit::multiline(&mut text).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).interactive(false));
        });
    });
}

impl FeedbackUi {
    /// Read the reports folder. With "always send" on, crash reports kept
    /// last time are queued at once.
    pub fn new(settings: &Settings) -> Self {
        if settings.share_usage {
            crate::services::reporting::record_usage();
        }
        Self::of(outbox(), settings)
    }

    fn of(outbox: Option<Outbox>, settings: &Settings) -> Self {
        let mut held = outbox.as_ref().map(Outbox::held).unwrap_or_default();
        if let (true, Some(o)) = (settings.send_crash_reports, &outbox) {
            held.retain_mut(|r| {
                r.installation_fingerprint = crate::services::reporting::fingerprint(true);
                r.contact_ok = false;
                r.installation_fingerprint.is_none() || o.release(r).is_err()
            });
        }
        let waiting = outbox.as_ref().map_or(0, |o| {
            o.set_aside_unidentified();
            o.pending().len()
        });
        Self::with(outbox, held, waiting, settings.send_crash_reports)
    }

    fn with(outbox: Option<Outbox>, held: Vec<Report>, waiting: usize, always_send: bool) -> Self {
        Self {
            outbox,
            open: false,
            kind: Kind::Bug,
            summary: String::new(),
            details: String::new(),
            contact_ok: true,
            held,
            crash_note: String::new(),
            always_send,
            waiting,
            sending: None,
            last_try: None,
            wait_reason: None,
            last_filed: None,
            note: None,
        }
    }

    /// No reports folder: nothing is kept or sent (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn disabled() -> Self {
        Self::with(None, Vec::new(), 0, false)
    }

    /// Open the window on `kind`.
    pub fn open(&mut self, kind: Kind) {
        self.kind = kind;
        self.note = None;
        self.open = true;
    }

    /// Send what is waiting while the editor is open: at once after a new
    /// report, otherwise once a minute. Call every frame.
    pub fn pump(&mut self, open: bool, services: Option<Services>, ctx: &egui::Context) {
        if let Some(rx) = &self.sending {
            match rx.poll() {
                Some(Ok((filed, wait))) => {
                    self.sending = None;
                    self.waiting = self.outbox.as_ref().map_or(0, |o| o.pending().len());
                    if let Some(last) = filed.into_iter().last() {
                        self.last_filed = Some(last);
                    }
                    self.wait_reason = wait;
                }
                None => return,
                // Kept quiet, as before: what is waiting is tried again in a minute.
                Some(Err(_)) => self.sending = None,
            }
        }
        if self.waiting == 0 || self.last_try.is_some_and(|t| t.elapsed() < RETRY_EVERY) {
            return;
        }
        let Some(outbox) = self.outbox.clone() else { return };
        self.last_try = Some(Instant::now());
        self.sending = Some(Background::spawn(ctx, "lt-feedback", move || {
            let (mut filed, mut wait) = feedback::send_matching(
                &outbox,
                |r| r.kind == Kind::Crash && r.installation_fingerprint.is_some(),
                crate::services::reporting::crash,
            );
            if let Some(signed) = services.filter(|_| open) {
                let (other, reason) = feedback::send_matching(
                    &outbox,
                    |r| r.kind != Kind::Crash && r.installation_fingerprint.is_some(),
                    |r| signed.send_feedback(r),
                );
                filed.extend(other);
                wait = wait.or(reason);
            } else if outbox.pending().iter().any(|r| r.kind != Kind::Crash) {
                wait = wait.or_else(|| Some("Sign in to send non-crash feedback.".into()));
            }
            (filed, wait)
        }));
    }

    fn queue(&mut self, report: &Report) -> Result<(), String> {
        let outbox = self.outbox.as_ref().ok_or("there is no settings folder to keep reports in")?;
        outbox.queue(report)?;
        self.waiting += 1;
        // Send now, not at the next minute.
        self.last_try = None;
        Ok(())
    }

    /// The crash prompt and the feedback window. `context` is a few facts
    /// about the app now (never project content). Returns true when a
    /// setting changed and should be saved.
    pub fn show(&mut self, ctx: &egui::Context, settings: &mut Settings, context: &[(&str, String)]) -> bool {
        let mut changed = self.crash_prompt(ctx, settings);
        changed |= self.window(ctx, context, settings);
        changed
    }

    fn crash_prompt(&mut self, ctx: &egui::Context, settings: &mut Settings) -> bool {
        // One prompt however many reports are kept: it shows the latest, and
        // the answer goes for all of them.
        let Some(report) = self.held.last().cloned() else { return false };
        let count = self.held.len();
        let unclean = report.crash.as_ref().is_some_and(|c| c.unclean_exit);
        let mut decision: Option<bool> = None;
        let title = if unclean { "LlandowEditor closed unexpectedly" } else { "LlandowEditor hit an error" };
        dialog::window(ctx, title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                let can_send = crate::services::reporting::fingerprint(true).is_some();
                report_body(ui, 500., |ui| {
                    if unclean {
                        ui.label("LlandowEditor did not close normally. You can ignore this if you shut down the computer or ended the app from Task Manager.");
                    } else if let Some(crash) = &report.crash {
                        ui.label("An error in LlandowEditor stopped the app.");
                        ui.monospace(crash.message.lines().next().unwrap_or_default());
                    }
                    if count > 1 {
                        let message = format!("{count} crash reports are waiting. This is the latest. Your answer applies to all of them.");
                        kit::notice(ui, icon::INFO, pal().ink, &message);
                    }
                    let prompt = ui.label("What were you doing when it happened? (optional)");
                    ui.add(
                        egui::TextEdit::multiline(&mut self.crash_note)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .hint_text("For example, saving a version after editing a map"),
                    )
                    .labelled_by(prompt.id);

                    dialog::heading(ui, "Crash reporting to tuning.wales");
                    ui.label("The report helps us fix errors. It includes the error, where it occurred, the build and your operating system. It never includes your files or map data.");
                    ui.label("No sign-in is needed. The report includes a crash identifier for this computer that survives reinstalling. Error text and traces may contain local paths.");
                    preview(ui, || {
                        self.held
                            .iter()
                            .rev()
                            .enumerate()
                            .map(|(i, r)| {
                                let note = if i == 0 { &self.crash_note } else { &r.details };
                                with_note(r, note, false).preview()
                            })
                            .collect::<Vec<_>>()
                            .join("\n\n")
                    });
                    if !can_send {
                        kit::notice(ui, icon::WARNING, pal().warning(), "This computer has no reporting identifier. You can keep editing offline.");
                    }
                    ui.checkbox(&mut self.always_send, "Always send crash reports without asking");
                });
                dialog::actions(ui, |ui| {
                    if dialog::secondary(ui, "Don't send", true).clicked() {
                        decision = Some(false);
                    }
                    let send_label = if count > 1 { format!("Send all {count} reports") } else { "Send report".to_string() };
                    if dialog::primary(ui, &send_label, can_send).clicked() {
                        decision = Some(true);
                    }
                });
            });
        let Some(send) = decision else { return false };
        // The note goes with the latest report, the one shown.
        let mut held = std::mem::take(&mut self.held);
        if let Some(latest) = held.last_mut() {
            *latest = with_note(latest, &self.crash_note, false);
        }
        if let Some(outbox) = &self.outbox {
            for r in &mut held {
                if send {
                    r.installation_fingerprint = crate::services::reporting::fingerprint(true);
                    r.contact_ok = false;
                }
                if !send {
                    outbox.discard_held(&r.report_id);
                } else if r.installation_fingerprint.is_some() && outbox.release(r).is_ok() {
                    self.waiting += 1;
                    self.last_try = None;
                }
            }
        }
        if send && let Some(outbox) = &self.outbox {
            self.held = outbox.held();
        }
        self.crash_note.clear();
        let mut changed = false;
        if send && self.always_send != settings.send_crash_reports {
            settings.send_crash_reports = self.always_send;
            changed = true;
        }
        changed
    }

    fn window(&mut self, ctx: &egui::Context, context: &[(&str, String)], settings: &mut Settings) -> bool {
        if !self.open {
            return false;
        }
        let mut changed = false;
        let mut open = true;
        let mut send = false;
        dialog::window(ctx, "Send feedback").open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
            let mut identified = false;
            report_body(ui, 540., |ui| {
                let categories = Kind::CHOOSABLE.map(|kind| kit::TabItem::new(kind, kind.label()));
                if let Some(kind) = kit::tabs(ui, self.kind, &categories) {
                    self.kind = kind;
                }
                let summary = ui.label("Summary");
                ui.add(
                    egui::TextEdit::singleline(&mut self.summary)
                        .char_limit(feedback::MAX_SUMMARY)
                        .desired_width(f32::INFINITY)
                        .hint_text(summary_hint(self.kind)),
                )
                .labelled_by(summary.id);
                let details = ui.label("Details");
                ui.add(
                    egui::TextEdit::multiline(&mut self.details)
                        .char_limit(feedback::MAX_DETAILS)
                        .desired_rows(6)
                        .desired_width(f32::INFINITY)
                        .hint_text(details_hint(self.kind)),
                )
                .labelled_by(details.id);
                ui.checkbox(&mut self.contact_ok, "You may email me about this (at my account's address)");
                ui.label("Feedback requires sign-in and includes a separate feedback identifier.");
                ui.weak(format!(
                    "The report includes build {BUILD}, {} {}, whether a project is open and how long the app has run. It never includes your files or map data.",
                    std::env::consts::OS, std::env::consts::ARCH
                ));
                let report = self.draft(context);
                identified = report.installation_fingerprint.is_some();
                preview(ui, || report.preview());
                self.status(ui);
                self.history(ui);
                kit::section(ui, "Optional reporting to tuning.wales", |ui| {
                    if ui.checkbox(&mut settings.share_usage, "Share installation and app opening counts").changed() {
                        changed = true;
                        if settings.share_usage {
                            crate::services::reporting::record_usage();
                        }
                    }
                    ui.weak("Counts the first use of each installed build and each time the app opens. Includes the build, platform and a usage identifier that survives reinstalling. No account or project data.");
                    ui.add_space(3.);
                    if ui.checkbox(&mut settings.send_crash_reports, "Send future crash reports automatically").changed() {
                        self.always_send = settings.send_crash_reports;
                        changed = true;
                    }
                    ui.weak("Crashes include error details, possible local paths and a separate persistent crash identifier.");
                    crate::outgoing_ui::link(ui);
                });
                if !identified {
                    kit::notice(ui, icon::WARNING, pal().warning(), "No reporting identifier available.");
                }
            });
            let hint = if identified { "Write a summary first" } else { "No reporting identifier available." };
            dialog::actions(ui, |ui| {
                send = dialog::primary(ui, "Send", identified && !self.summary.trim().is_empty()).on_disabled_hover_text(hint).clicked();
                if let Some(note) = &self.note {
                    ui.add(egui::Label::new(note).truncate()).on_hover_text(note);
                }
            });
        });
        if send {
            let report = self.draft(context);
            match self.queue(&report) {
                Ok(()) => {
                    self.summary.clear();
                    self.details.clear();
                    self.note = Some("Saved for delivery when your account reconnects.".into());
                }
                Err(e) => self.note = Some(format!("Not saved: {e}")),
            }
        }
        if !open {
            self.open = false;
        }
        changed
    }

    fn draft(&self, context: &[(&str, String)]) -> Report {
        let mut r = Report::new(self.kind, &self.summary, &self.details, BUILD);
        r.contact_ok = self.contact_ok;
        r.installation_fingerprint = crate::services::reporting::fingerprint(false);
        r.context = context.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        r
    }

    fn status(&self, ui: &mut egui::Ui) {
        if let Some(sent) = &self.last_filed {
            match &sent.reference {
                Some(r) => ui.label(format!("Sent \"{}\". Our reference is {r}: quote it if you write to us.", sent.report.summary)),
                None => ui.label(format!("Sent \"{}\".", sent.report.summary)),
            };
        }
        if self.waiting > 0 {
            let what = if self.waiting == 1 { "1 report is".to_string() } else { format!("{} reports are", self.waiting) };
            let why = match (&self.sending, &self.wait_reason) {
                (Some(_), _) => "sending now".to_string(),
                (None, Some(reason)) => format!("waiting: {reason}. It is tried again every minute while LlandowEditor is open"),
                (None, None) => "waiting to be sent".to_string(),
            };
            ui.weak(format!("{what} {why}."));
        }
    }

    fn history(&self, ui: &mut egui::Ui) {
        let Some(outbox) = &self.outbox else { return };
        egui::CollapsingHeader::new("Your reports").show(ui, |ui| {
            let sent = outbox.sent();
            if sent.is_empty() {
                ui.weak("None sent yet.");
                return;
            }
            egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                egui::Grid::new("feedback-history").num_columns(3).striped(true).show(ui, |ui| {
                    for s in sent {
                        ui.label(s.reference.as_deref().unwrap_or("—"));
                        ui.label(s.report.kind.id());
                        ui.label(&s.report.summary);
                        ui.end_row();
                    }
                });
            });
        });
    }
}

fn with_note(report: &Report, note: &str, contact_ok: bool) -> Report {
    let mut r = report.clone();
    r.details = note.trim().chars().take(feedback::MAX_DETAILS).collect();
    r.contact_ok = contact_ok;
    r.installation_fingerprint = crate::services::reporting::fingerprint(true);
    r
}

fn summary_hint(kind: Kind) -> &'static str {
    match kind {
        Kind::Bug => "For example: the 2D view goes blank after Undo",
        Kind::Problem => "For example: I can't find how to import a KP file",
        Kind::Feature => "For example: show axis values in the map list",
        _ => "One line about it",
    }
}

fn details_hint(kind: Kind) -> &'static str {
    match kind {
        Kind::Bug => "What did you do, what did you expect, and what happened instead? Does it happen every time?",
        Kind::Problem => "What were you trying to do, and where did you get stuck?",
        Kind::Feature => "What would you like LlandowEditor to do, and how would it help your work?",
        _ => "Anything you would like us to know",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    type State = (FeedbackUi, Settings, bool);

    fn temp_outbox() -> Outbox {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        Outbox::new(std::env::temp_dir().join(format!("lt-feedback-ui-{}-{n}", std::process::id())))
    }

    fn harness(ui_state: FeedbackUi) -> Harness<'static, State> {
        let mut h = crate::test_harness().with_size([900.0, 900.0]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (fb, settings, saved): &mut State| {
                if fb.show(ui.ctx(), settings, &[("Project open", "no".into())]) {
                    *saved = true;
                }
            },
            (ui_state, Settings::default(), false),
        );
        h.run();
        h
    }

    #[test]
    fn feedback_keeps_send_in_view_with_large_type_and_long_text() {
        use crate::theme::{self, ThemeKind};
        let mut fb = FeedbackUi::with(None, Vec::new(), 0, false);
        fb.open(Kind::Feature);
        fb.summary = "Show axis values in the map list".into();
        let mut h = harness(fb);
        for (size, look, body) in [([760., 840.], ThemeKind::Light, theme::BODY_SIZE), ([410., 436.], ThemeKind::HighContrast, 21.)] {
            h.set_size(size.into());
            theme::apply_look(&h.ctx, look, body);
            if look == ThemeKind::HighContrast {
                h.state_mut().0.details = "Axis values\n".repeat(30);
            }
            h.run();
            let screen = h.ctx.content_rect();
            let send = h.get_by_label("Send").rect();
            assert!(screen.contains_rect(send), "{send:?} must stay in {screen:?}");
            assert!(h.get_by_label("Report a bug").rect().bottom() < send.top());
            #[cfg(feature = "render-tests")]
            if let Some(out) = std::env::var_os("LT_RENDER_DIR") {
                h.render().unwrap().save(PathBuf::from(out).join(format!("feedback-{look:?}.png"))).unwrap();
            }
        }
    }

    #[test]
    fn a_feature_request_is_written_and_queued() {
        let outbox = temp_outbox();
        let mut fb = FeedbackUi::with(Some(outbox.clone()), Vec::new(), 0, false);
        fb.open(Kind::Bug);
        let mut h = harness(fb);
        assert!(h.get_by_label("Send").accesskit_node().is_disabled(), "no summary yet");
        h.get_by_label("Request a feature").click();
        h.run();
        h.get_all_by_role(egui::accesskit::Role::TextInput).next().unwrap().click();
        h.run();
        h.get_all_by_role(egui::accesskit::Role::TextInput).next().unwrap().type_text("Axis values in the map list");
        h.run();
        assert_eq!(h.state().0.summary, "Axis values in the map list");
        assert_eq!(h.state().0.kind, Kind::Feature);
        h.get_by_label("Send").click();
        h.run();
        let pending = outbox.pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, Kind::Feature);
        assert_eq!(pending[0].summary, "Axis values in the map list");
        assert_eq!(pending[0].context, vec![("Project open".to_string(), "no".to_string())]);
        assert_eq!(pending[0].installation_fingerprint, crate::services::reporting::fingerprint(false));
        assert!(h.query_by_label_contains("Saved for delivery").is_some());
        assert_eq!(h.state().0.waiting, 1);
        let _ = fs::remove_dir_all(outbox.root());
    }

    #[test]
    fn a_report_queued_without_an_identifier_is_not_counted_as_waiting() {
        let outbox = temp_outbox();
        outbox.queue(&Report::new(Kind::Bug, "From an earlier editor", "", BUILD)).unwrap();
        let mut new = Report::new(Kind::Bug, "From this one", "", BUILD);
        new.installation_fingerprint = crate::services::reporting::fingerprint(false);
        outbox.queue(&new).unwrap();
        assert_eq!(FeedbackUi::of(Some(outbox.clone()), &Settings::default()).waiting, 1);
        assert_eq!(outbox.pending(), [new]);
        assert_eq!(fs::read_dir(outbox.root().join("refused")).unwrap().count(), 1);
        let _ = fs::remove_dir_all(outbox.root());
    }

    #[test]
    fn a_kept_crash_is_sent_only_when_the_user_says() {
        let outbox = temp_outbox();
        let crash = Report::crash(
            BUILD,
            Crash {
                message: "boom".into(),
                location: "x.rs:1:1".into(),
                thread: "main".into(),
                backtrace: "trace".into(),
                unclean_exit: false,
            },
        );
        outbox.hold(&crash).unwrap();
        let unclean = Report::crash(BUILD, Crash { unclean_exit: true, ..Default::default() });
        outbox.hold(&unclean).unwrap();
        let mut h = harness(FeedbackUi::with(Some(outbox.clone()), outbox.held(), 0, false));
        h.get_by_label("Always send crash reports without asking").click();
        h.run();
        h.get_by_label("Send all 2 reports").click();
        h.run();
        h.run();
        // Both went on the one answer.
        assert_eq!(outbox.pending().len(), 2);
        assert!(outbox.held().is_empty());
        assert!(h.state().1.send_crash_reports);
        assert!(h.state().2, "the setting is saved");
        assert!(h.query_by_label("Send all 2 reports").is_none(), "the prompt is gone");
        let _ = fs::remove_dir_all(outbox.root());
    }

    #[test]
    fn dont_send_discards_the_crash_report() {
        let outbox = temp_outbox();
        outbox.hold(&Report::crash(BUILD, Crash { unclean_exit: true, ..Default::default() })).unwrap();
        let mut h = harness(FeedbackUi::with(Some(outbox.clone()), outbox.held(), 0, false));
        assert!(h.query_by_label("LlandowEditor closed unexpectedly").is_some());
        h.get_by_label("Don't send").click();
        h.run();
        assert!(outbox.held().is_empty());
        assert!(outbox.pending().is_empty());
        assert!(!h.state().1.send_crash_reports);
        let _ = fs::remove_dir_all(outbox.root());
    }

    #[test]
    fn several_kept_crashes_are_asked_about_once() {
        let outbox = temp_outbox();
        for _ in 0..3 {
            outbox.hold(&Report::crash(BUILD, Crash { unclean_exit: true, ..Default::default() })).unwrap();
        }
        let mut h = harness(FeedbackUi::with(Some(outbox.clone()), outbox.held(), 0, false));
        assert!(h.query_by_label_contains("3 crash reports are waiting").is_some());
        #[cfg(feature = "render-tests")]
        if let Some(out) = std::env::var_os("LT_RENDER_DIR") {
            h.render().unwrap().save(PathBuf::from(out).join("crash-report.png")).unwrap();
        }
        h.get_by_label("Don't send").click();
        h.run();
        h.run();
        // One answer cleared all three, and the prompt does not come back.
        assert!(h.query_by_label("LlandowEditor closed unexpectedly").is_none());
        assert!(outbox.held().is_empty());
        assert!(outbox.pending().is_empty());
        let _ = fs::remove_dir_all(outbox.root());
    }
}
