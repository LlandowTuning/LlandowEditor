//! The parts of the Plugins window that deal with a plugin's settings and its
//! sign-in (interface 1, revision 4), and what the permissions screen says in plain
//! words about enabling a plugin.
//!
//! Every call into a plugin made here (sign in, poll, sign out, status) runs
//! on a background thread; the window only starts them and takes their
//! answers each frame. What the user types into a sign-in form is passed to the
//! plugin once and cleared from the window at once; the session that comes
//! back goes to the operating system's credential store and nowhere else, and
//! the plugin's log lines from account calls are not copied to the console.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};
use le_ext::account::{self, POLL_FOR, SignInAnswer};
use le_ext::{AccountMode, Capability, Manifest, ServiceAnswer, SettingKind, Status};
use le_services::{ProviderState, ServiceKind};

mod delivery;

use super::PluginsWindow;
use crate::app::background::Background;
use crate::chrome::icon;
use crate::kit::{command, notice};
use crate::theme::pal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Op {
    SignIn,
    Poll,
    SignOut,
    Status,
}

impl Op {
    fn key(self) -> &'static str {
        match self {
            Op::SignIn => "sign_in",
            Op::Poll => "sign_in_poll",
            Op::SignOut => "sign_out",
            Op::Status => "status",
        }
    }
}

pub(super) struct Job {
    plugin_id: String,
    hash: String,
    op: Op,
    cancel: Arc<AtomicBool>,
    rx: Background<Result<ServiceAnswer, String>>,
}

/// A sign-in that is waiting for the user to finish elsewhere.
pub(super) struct Flow {
    plugin_id: String,
    hash: String,
    title: String,
    /// The host the page is on, for the user to see.
    host: Option<String>,
    user_code: Option<String>,
    poll_seconds: u32,
    resume: String,
    started: Instant,
    next_poll: Instant,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
pub(super) struct AccountUi {
    jobs: Vec<Job>,
    flow: Option<Flow>,
    /// Plugins whose status was asked since the last change that makes it worth asking again.
    status_asked: BTreeSet<String>,
    /// Invalidates any other viewport's catalogue as soon as sign-out starts,
    /// even before a provider responds or if the same account signs in again.
    delivery_epoch: u64,
}

impl AccountUi {
    /// A lock affects every plugin. Cancelling a prompt affects only its owner.
    /// Disconnect queued successes as well as signalling active workers.
    fn cancel_sign_in(&mut self, plugin: Option<&str>) {
        let matches = |id: &str| plugin.is_none_or(|p| p == id);
        if let Some(flow) = self.flow.take_if(|f| matches(&f.plugin_id)) {
            flow.cancel.store(true, Ordering::SeqCst);
        }
        self.jobs.retain(|job| {
            if matches!(job.op, Op::SignIn | Op::Poll) && matches(&job.plugin_id) {
                job.cancel.store(true, Ordering::SeqCst);
                return false;
            }
            true
        });
    }
}

/// A draft stays in its own viewport. The shared plugin manager can be lent
/// to another window without taking half-completed sign-in fields with it.
#[derive(Default)]
pub(super) struct Forms {
    owner: Option<(String, u64)>,
    /// What is typed in the sign-in form, by field id. Cleared when Sign in is pressed.
    form: BTreeMap<String, String>,
    /// The plugin whose settings form is open, and what is typed in it.
    configuring: Option<String>,
    edits: BTreeMap<String, String>,
    /// Secret settings that have a value (not the value), for the form.
    secret_set: BTreeSet<String>,
    error: Option<String>,
    confirm_forget: bool,
    delivery: Option<delivery::Delivery>,
}

fn host_of(url: &str) -> Option<String> {
    // The editor has already checked that this is an https address on a declared host.
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#', ':']).next()?;
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// What enabling the plugin means beyond the list of permissions.
pub(crate) fn acceptance_lines(m: &Manifest) -> Vec<String> {
    let mut lines = Vec::new();
    if !m.hosts.is_empty() {
        lines.push(format!("It may connect to {}, over HTTPS only, and to no other address.", m.hosts.join(", ")));
    }
    if let Some(a) = &m.account {
        let how = match a.mode {
            AccountMode::Form => format!(
                "asks you for {} in a form in this window",
                a.fields.iter().map(|f| f.label.as_str()).collect::<Vec<_>>().join(", ")
            ),
            AccountMode::Browser => "opens a page in your web browser for you to sign in".to_string(),
        };
        let at = if m.hosts.is_empty() { String::new() } else { format!(" at {}", m.hosts.join(", ")) };
        lines.push(format!(
            "Sign-in is required to use this plugin. It signs you in to \"{}\"{at}: it {how}. What you type is given to the plugin once and not kept; the session it gets back is kept in your operating system's credential store and given only to this plugin.",
            a.title
        ));
    }
    if m.account.as_ref().is_some_and(|a| a.delivery) {
        lines.push("After sign-in you can request a list of plugins and download individual packages for review. You choose which ones to install and enable.".into());
    }
    if !m.settings.is_empty() {
        let labels: Vec<&str> = m.settings.iter().map(|s| s.label.as_str()).collect();
        let secret = m.settings.iter().any(|s| s.kind == SettingKind::Secret);
        lines.push(format!(
            "It has settings you fill in: {}.{}",
            labels.join(", "),
            if secret {
                " Secret ones are kept in your operating system's credential store, and the plugin is given them."
            } else {
                " The plugin is given them."
            }
        ));
    }
    for s in &m.services {
        let types = s.extensions.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join(", ");
        let when = match s.kind() {
            ServiceKind::Checksum => "when a project that uses it is verified, corrected or exported".to_string(),
            ServiceKind::Identify => "when a file is identified".to_string(),
            ServiceKind::FileConvert => format!("when you open or import a file of type {types}"),
            ServiceKind::MapConvert => format!("when you import map definitions of type {types}"),
            ServiceKind::Detect => "when you detect maps".to_string(),
        };
        lines.push(format!("Its {} service \"{}\" is called by the editor {when}.", s.kind().key(), s.title));
    }
    if !m.services.is_empty() {
        lines.push("The editor calls its services by itself, without asking you each time.".to_string());
    }
    if !m.commands.is_empty() {
        let titles: Vec<&str> = m.commands.iter().map(|c| c.title.as_str()).collect();
        lines.push(format!("Its commands ({}) run manually by default.", titles.join(", ")));
        if m.commands.iter().any(|c| le_ext::trust::eligible_detector(m, &c.id)) {
            lines.push("Find maps runs enabled detectors when you request a scan.".into());
        }
    }
    lines.push(
        if m.requested().is_empty() {
            "This plugin can run only while enabled."
        } else {
            "Enabling this plugin allows all listed permissions. Disable it to stop future calls."
        }
        .to_string(),
    );
    lines
}

/// Enabling and installing use the same disclosures, including automatic
/// services and the hosts used for signing in.
pub(super) fn disclosures(ui: &mut egui::Ui, manifest: &Manifest) {
    for line in acceptance_lines(manifest) {
        ui.horizontal_top(|ui| {
            let (dot, _) = ui.allocate_exact_size(egui::vec2(8., ui.text_style_height(&egui::TextStyle::Body)), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 2., pal().accent);
            ui.add(egui::Label::new(line).wrap());
        });
    }
}

fn input(ui: &mut egui::Ui, label: &str, value: &mut String, secret: bool, hint: &str) {
    let name = ui.add(egui::Label::new(RichText::new(label).strong()).wrap());
    let width = ui.available_width().min(360.);
    let edit = egui::TextEdit::singleline(value).password(secret).hint_text(hint).desired_width(width);
    let mut output = edit.show(ui);
    output.response.response.labelled_by(name.id);
    if secret {
        // Undo history lives in egui even after the draft itself is cleared.
        output.state.clear_undoer();
    }
}

impl PluginsWindow {
    pub(super) fn reset_forms(&mut self) {
        self.forms = Forms::default();
    }

    fn prepare_forms(&mut self, m: &Manifest) {
        if self.forms.owner.as_ref().is_none_or(|(id, generation)| *id != m.id || *generation != self.manager.generation) {
            self.reset_forms();
            self.forms.owner = Some((m.id.clone(), self.manager.generation));
        }
    }

    fn caps_of(&self, m: &Manifest, hash: &str) -> BTreeSet<Capability> {
        match self.manager.grants.status_for(m, hash) {
            Status::Granted(caps) => caps,
            _ => BTreeSet::new(),
        }
    }

    /// The state of a plugin now, from its settings, session and last status answer.
    pub(super) fn state_of(&self, m: &Manifest, hash: &str) -> ProviderState {
        self.manager.env.state_of(m, &self.caps_of(m, hash))
    }

    /// Start an account operation of an enabled, checked plugin on a background thread.
    fn spawn_account(&mut self, plugin_id: &str, op: Op, args: serde_json::Value, cancel: Arc<AtomicBool>) {
        let Some(found) = self.manager.found.iter().find(|f| f.id() == plugin_id) else { return };
        match self.account_job(found, op.key(), args, cancel.clone(), None, Ok) {
            Ok(rx) => self.manager.acct.jobs.push(Job { plugin_id: plugin_id.to_string(), hash: found.hash.clone(), op, cancel, rx }),
            Err(e) => self.note = Some((false, e)),
        }
    }

    /// Account calls share the same worker, host protections and cancellation.
    /// A delivery's receiver stays in the window that requested it. Parsing and
    /// package validation also run on the worker, without blocking a frame.
    fn account_job<T: Send + 'static>(
        &self,
        found: &le_ext::Found,
        op: &'static str,
        args: serde_json::Value,
        cancel: Arc<AtomicBool>,
        session: Option<&le_ext::Session>,
        complete: impl FnOnce(ServiceAnswer) -> Result<T, String> + Send + 'static,
    ) -> Result<Background<Result<T, String>>, String> {
        let manifest = found.manifest.as_ref().map_err(Clone::clone)?;
        let loaded = self.manager.loaded.get(&found.hash).ok_or("The plugin is still being checked.")?.clone()?;
        let caps = self.caps_of(manifest, &found.hash);
        if !caps.contains(&Capability::Net) {
            return Err("Enable the plugin to use its account.".into());
        }
        let env = self.manager.env.env_for(manifest, &caps)?;
        if session.is_some() && (env.session.as_ref() != session || !env.state.is_ready()) {
            return Err("Sign in again to view available plugins.".into());
        }
        let (host, grants, ctx) = (self.manager.host().clone(), self.manager.grants.clone(), self.manager.repaint.clone());
        Ok(Background::start(ctx, "plugin-account", move || {
            host.call_account(&loaded, &grants, env, op, args, cancel).map_err(|e| e.to_string()).and_then(complete)
        }))
    }

    fn forget_delivery(&mut self) {
        self.manager.acct.delivery_epoch = self.manager.acct.delivery_epoch.wrapping_add(1);
        self.forms.delivery = None;
    }

    fn manifest_of(&self, plugin_id: &str) -> Option<(Manifest, String)> {
        let f = self.manager.found.iter().find(|f| f.id() == plugin_id)?;
        f.manifest.clone().ok().map(|m| (m, f.hash.clone()))
    }

    /// The user pressed Sign in. What was typed goes to the plugin and is cleared here.
    fn start_sign_in(&mut self, plugin_id: &str) {
        let Some((m, _)) = self.manifest_of(plugin_id) else { return };
        let typed = std::mem::take(&mut self.forms.form);
        let args = match m.account.as_ref().map(|a| a.mode) {
            Some(AccountMode::Form) => {
                serde_json::Value::Object(typed.into_iter().map(|(k, v)| (k, serde_json::Value::String(v))).collect())
            }
            _ => serde_json::json!({}),
        };
        self.note = None;
        self.spawn_account(plugin_id, Op::SignIn, args, Arc::new(AtomicBool::new(false)));
    }

    fn start_sign_out(&mut self, plugin_id: &str) {
        self.forget_delivery();
        self.manager.acct.flow = None;
        self.spawn_account(plugin_id, Op::SignOut, serde_json::json!({}), Arc::new(AtomicBool::new(false)));
    }

    /// Ask for the status of every plugin that has one, is signed in and has not been asked
    /// yet: at start-up (once the checks are done), after sign-in and after a setting changed.
    fn ask_pending_statuses(&mut self) {
        if self.is_checking() {
            return;
        }
        let ids: Vec<String> = self
            .manager
            .found
            .iter()
            .filter_map(|f| {
                let m = f.manifest.as_ref().ok()?;
                m.account.as_ref().filter(|a| a.status)?;
                let caps = self.caps_of(m, &f.hash);
                let ok = matches!(self.manager.loaded.get(&f.hash), Some(Ok(_)))
                    && caps.contains(&Capability::Net)
                    && self.manager.env.session(&m.id).ok().flatten().is_some();
                (ok && self.manager.env.status(&m.id).is_none()
                    && !self.manager.acct.status_asked.contains(&m.id)
                    && !self.manager.acct.jobs.iter().any(|j| j.plugin_id == m.id))
                .then(|| m.id.clone())
            })
            .collect();
        for id in ids {
            self.manager.acct.status_asked.insert(id.clone());
            self.spawn_account(&id, Op::Status, serde_json::json!({}), Arc::new(AtomicBool::new(false)));
        }
    }

    /// Take the answers of finished account calls and drive a waiting sign-in.
    /// Called every frame.
    pub(super) fn poll_account(&mut self) {
        let mut done = Vec::new();
        let mut i = 0;
        while i < self.manager.acct.jobs.len() {
            match self.manager.acct.jobs[i].rx.answer("the plugin thread ended without an answer") {
                Some(r) => done.push((self.manager.acct.jobs.remove(i), r)),
                None => i += 1,
            }
        }
        for (job, result) in done {
            self.finish(job, result);
        }
        self.poll_delivery();
        self.ask_pending_statuses();
        // A waiting sign-in: poll when it is due, and give up after ten minutes.
        if let Some(flow) = &self.manager.acct.flow {
            let id = flow.plugin_id.clone();
            let enabled = self.manager.found.iter().any(|f| {
                f.hash == flow.hash
                    && f.manifest
                        .as_ref()
                        .is_ok_and(|m| m.id == id && matches!(self.manager.grants.status_for(m, &f.hash), Status::Granted(_)))
            });
            if !enabled {
                self.manager.acct.cancel_sign_in(Some(&id));
            } else if flow.started.elapsed() > POLL_FOR {
                let title = flow.title.clone();
                self.manager.acct.cancel_sign_in(Some(&id));
                self.note = Some((false, format!("The sign-in to {title} took too long and was stopped.")));
            } else if Instant::now() >= flow.next_poll && !self.manager.acct.jobs.iter().any(|j| j.plugin_id == id) && !self.locked {
                let (resume, cancel) = (flow.resume.clone(), flow.cancel.clone());
                self.spawn_account(&id, Op::Poll, account::poll_args(&resume), cancel);
                if let Some(f) = &mut self.manager.acct.flow {
                    f.next_poll = Instant::now() + Duration::from_secs(f.poll_seconds as u64);
                }
            }
        }
        if self.manager.acct.flow.is_some()
            && let Some(ctx) = &self.manager.repaint
        {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn finish(&mut self, job: Job, result: Result<ServiceAnswer, String>) {
        let Some((m, hash)) = self.manifest_of(&job.plugin_id) else { return };
        if job.hash != hash || !matches!(self.manager.grants.status_for(&m, &hash), Status::Granted(_)) {
            return;
        }
        let title = m.account_title().unwrap_or(&m.name).to_string();
        match job.op {
            Op::SignOut => {
                // The editor forgets the session whatever the plugin answered.
                match self.manager.env.clear_session(&m.id) {
                    Ok(()) => self.note = Some((true, format!("Signed out of {title}."))),
                    Err(e) => self.note = Some((false, format!("{}: {e}", m.name))),
                }
                self.manager.acct.status_asked.remove(&m.id);
                self.manager.module_changed(&m.id);
            }
            Op::Status => {
                let state = match result
                    .and_then(|a| a.result.ok_or_else(|| format!("{} gave no answer to status", m.name)))
                    .and_then(|b| account::parse_status(&b, &m))
                {
                    Ok(state) => state,
                    Err(reason) => ProviderState::Unavailable { reason: format!("{}: {reason}", m.name) },
                };
                self.manager.env.set_status(&m.id, Some(state));
                self.manager.module_changed(&m.id);
            }
            Op::SignIn | Op::Poll => {
                let answer = result
                    .and_then(|a| a.result.ok_or_else(|| format!("{} gave no answer", m.name)))
                    .and_then(|b| account::parse_sign_in(&b, &m, now_unix()));
                match answer {
                    Err(e) => {
                        self.manager.acct.flow = None;
                        self.note = Some((false, e));
                    }
                    Ok(SignInAnswer::Failed { message }) => {
                        self.manager.acct.flow = None;
                        self.note = Some((false, format!("{title}: {message}")));
                    }
                    Ok(SignInAnswer::SignedIn { session }) => {
                        self.manager.acct.flow = None;
                        self.forget_delivery();
                        let name = session.name.clone();
                        match self.manager.env.set_session(&m.id, session) {
                            Ok(()) => {
                                self.note = Some((
                                    true,
                                    if name.is_empty() {
                                        format!("Signed in to {title}.")
                                    } else {
                                        format!("Signed in to {title} as {name}.")
                                    },
                                ));
                                self.manager.acct.status_asked.remove(&m.id);
                            }
                            Err(e) => self.note = Some((false, format!("{}: the session could not be kept: {e}", m.name))),
                        }
                        self.manager.module_changed(&m.id);
                    }
                    Ok(SignInAnswer::Pending { open_url, user_code, poll_seconds, resume }) => {
                        if job.op == Op::SignIn {
                            // The page opens only as the direct result of the user pressing Sign in, never from a poll.
                            if let (Some(url), Some(ctx)) = (&open_url, &self.manager.repaint) {
                                ctx.open_url(egui::OpenUrl::new_tab(url));
                            }
                            self.manager.acct.flow = Some(Flow {
                                plugin_id: m.id.clone(),
                                hash,
                                title,
                                host: open_url.as_deref().and_then(host_of),
                                user_code,
                                poll_seconds,
                                resume,
                                started: Instant::now(),
                                next_poll: Instant::now() + Duration::from_secs(poll_seconds as u64),
                                cancel: Arc::new(AtomicBool::new(false)),
                            });
                        } else if let Some(f) = &mut self.manager.acct.flow {
                            f.poll_seconds = poll_seconds;
                            f.resume = resume;
                            if user_code.is_some() {
                                f.user_code = user_code;
                            }
                        }
                    }
                }
            }
        }
        if let Some(ctx) = &self.manager.repaint {
            ctx.request_repaint();
        }
    }

    /// Whether the plugin is being asked something right now.
    fn busy(&self, plugin_id: &str) -> bool {
        self.manager.acct.jobs.iter().any(|j| j.plugin_id == plugin_id && j.op != Op::Status)
    }

    /// Drop pending replies so disabling and immediately enabling the same
    /// package cannot finish a sign-in that was started before the change.
    pub(super) fn stop_account_jobs(&mut self, id: &str) {
        self.manager.acct.cancel_sign_in(Some(id));
        self.manager.acct.jobs.retain(|j| j.plugin_id != id);
        self.manager.acct.status_asked.remove(id);
        self.manager.acct.delivery_epoch = self.manager.acct.delivery_epoch.wrapping_add(1);
        self.manager.env.set_status(id, None);
        self.reset_forms();
    }

    /// The editor locked: a sign-in in progress is dropped.
    pub(super) fn lock_account(&mut self) {
        self.manager.acct.cancel_sign_in(None);
    }

    /// The plugin header shows readiness. Only repeat actionable details.
    pub(super) fn state_ui(&self, ui: &mut egui::Ui, m: &Manifest, hash: &str) {
        if matches!(self.manager.grants.status_for(m, hash), Status::Granted(_))
            && let Some(message) = self.state_of(m, hash).message()
        {
            notice(ui, icon::WARNING, pal().warning(), message);
        }
    }

    pub(super) fn acceptance_ui(&self, ui: &mut egui::Ui, m: &Manifest) {
        ui.add_space(4.);
        ui.label(RichText::new("What the plugin can do").strong());
        disclosures(ui, m);
    }

    /// Account and settings fields are stacked to fit the narrow details pane.
    pub(super) fn account_ui(&mut self, ui: &mut egui::Ui, m: &Manifest, hash: &str) {
        let Some(a) = &m.account else { return };
        self.prepare_forms(m);
        ui.add(egui::Label::new(RichText::new(&a.title).strong()).wrap());
        if !self.caps_of(m, hash).contains(&Capability::Net) {
            ui.label("Enable this plugin to sign in.");
            return;
        }
        if let Some(flow) = self.manager.acct.flow.as_ref().filter(|f| f.plugin_id == m.id) {
            ui.label(format!("Waiting for you to finish signing in to {}…", flow.title));
            if let Some(host) = &flow.host {
                ui.add(egui::Label::new(format!("The page is on {host}.")).wrap());
            }
            if let Some(code) = &flow.user_code {
                ui.label(RichText::new("Your code").small().color(pal().muted));
                ui.add(egui::Label::new(RichText::new(code).monospace().strong().size(18.)).wrap());
            }
            let left = POLL_FOR.saturating_sub(flow.started.elapsed()).as_secs();
            ui.label(RichText::new(format!("Time remaining {}:{:02}", left / 60, left % 60)).color(pal().muted));
            if ui.button("Cancel").clicked() {
                self.manager.acct.cancel_sign_in(Some(&m.id));
                self.note = Some((true, "Sign-in cancelled.".into()));
            }
            return;
        }
        let busy = self.busy(&m.id);
        let session = self.manager.env.session(&m.id).ok().flatten();
        if let Some(s) = session {
            let text = if s.name.is_empty() { "Signed in".to_owned() } else { format!("Signed in as {}", s.name) };
            notice(ui, icon::CHECK, pal().success(), &text);
            if a.delivery && self.state_of(m, hash).is_ready() && !busy {
                self.delivery_ui(ui, m, hash, &s);
            }
            if command(ui, icon::EXIT, "Sign out", false, !busy).clicked() {
                self.start_sign_out(&m.id);
            }
        } else {
            if a.mode == AccountMode::Form {
                for f in &a.fields {
                    let text = self.forms.form.entry(f.id.clone()).or_default();
                    ui.push_id(("account", &m.id, hash, &f.id), |ui| input(ui, &f.label, text, f.secret, ""));
                }
            } else if let Some(host) = m.hosts.first() {
                if m.hosts.len() == 1 {
                    ui.add(egui::Label::new(format!("Sign in opens {host} in your web browser.")).wrap());
                } else {
                    ui.add(
                        egui::Label::new(format!("Sign in opens your web browser. Allowed sites include {}.", m.hosts.join(", "))).wrap(),
                    );
                }
            }
            ui.add_space(3.);
            if command(ui, icon::PERSON, "Sign in…", true, !busy).clicked() {
                self.start_sign_in(&m.id);
            }
        }
        if busy {
            ui.label("Working…");
        }
    }

    pub(super) fn settings_ui(&mut self, ui: &mut egui::Ui, m: &Manifest) {
        if m.settings.is_empty() {
            return;
        }
        self.prepare_forms(m);
        if self.forms.configuring.as_deref() != Some(m.id.as_str()) {
            if command(ui, icon::SETTINGS, "Configure…", false, true).clicked() {
                self.open_settings(m);
            }
            return;
        }
        for s in &m.settings {
            let label = if s.required { format!("{} (required)", s.label) } else { s.label.clone() };
            let hint = if self.forms.secret_set.contains(&s.id) { "Saved. Type to replace." } else { "Not set" };
            let text = self.forms.edits.entry(s.id.clone()).or_default();
            ui.push_id(("setting", &m.id, &s.id), |ui| match s.kind {
                SettingKind::Text => input(ui, &label, text, false, ""),
                SettingKind::Secret => input(ui, &label, text, true, hint),
                SettingKind::Choice => {
                    let name = ui.add(egui::Label::new(RichText::new(label).strong()).wrap());
                    egui::ComboBox::from_id_salt("choice")
                        .selected_text(text.as_str())
                        .width(ui.available_width().min(360.))
                        .wrap()
                        .show_ui(ui, |ui| {
                            for c in &s.choices {
                                ui.selectable_value(text, c.clone(), c);
                            }
                        })
                        .response
                        .labelled_by(name.id);
                }
            });
            if !s.help.is_empty() {
                ui.add(egui::Label::new(RichText::new(&s.help).small().color(pal().muted)).wrap());
            }
            ui.add_space(3.);
        }
        if let Some(e) = &self.forms.error {
            notice(ui, icon::WARNING, pal().warning(), e);
        }
        ui.horizontal_wrapped(|ui| {
            if command(ui, icon::SAVE, "Save settings", true, true).clicked() {
                self.save_settings(m);
            }
            if ui.button("Cancel").clicked() {
                self.close_settings();
            }
        });
        ui.separator();
        if self.forms.confirm_forget {
            notice(ui, icon::WARNING, pal().warning(), &format!("Remove all settings and the sign-in for {}?", m.name));
            ui.horizontal_wrapped(|ui| {
                if ui.button("Yes, forget them").clicked() {
                    self.forget_delivery();
                    match self.manager.env.forget(&m.id) {
                        Ok(()) => self.note = Some((true, format!("Forgot the settings of {}.", m.name))),
                        Err(e) => self.note = Some((false, e)),
                    }
                    self.manager.acct.status_asked.remove(&m.id);
                    self.close_settings();
                    self.manager.module_changed(&m.id);
                }
                if ui.button("No").clicked() {
                    self.forms.confirm_forget = false;
                }
            });
        } else if ui
            .link("Forget settings")
            .on_hover_text("Remove every setting of this plugin, secret ones too, and its sign-in")
            .clicked()
        {
            self.forms.confirm_forget = true;
        }
    }

    fn open_settings(&mut self, m: &Manifest) {
        self.forms.error = None;
        self.forms.confirm_forget = false;
        self.forms.edits.clear();
        self.forms.secret_set.clear();
        for s in &m.settings {
            if s.kind == SettingKind::Secret {
                // The value is never shown; only whether there is one.
                if self.manager.env.setting(m, &s.id).map(|v| !v.is_empty()).unwrap_or(false) {
                    self.forms.secret_set.insert(s.id.clone());
                }
            } else {
                self.forms.edits.insert(s.id.clone(), self.manager.env.setting(m, &s.id).unwrap_or_default());
            }
        }
        self.forms.configuring = Some(m.id.clone());
    }

    fn close_settings(&mut self) {
        self.forms.confirm_forget = false;
        self.forms.configuring = None;
        self.forms.edits.clear();
        self.forms.secret_set.clear();
        self.forms.error = None;
    }

    /// Check every typed value, then keep them all or none.
    fn save_settings(&mut self, m: &Manifest) {
        let mut changes = Vec::new();
        for s in &m.settings {
            let typed = self.forms.edits.get(&s.id).cloned().unwrap_or_default();
            // A secret left empty stays as it is.
            if s.kind == SettingKind::Secret && typed.is_empty() {
                continue;
            }
            if let Err(e) = s.check(&typed) {
                self.forms.error = Some(format!("{}: {e}", s.label));
                return;
            }
            let before = self.manager.env.setting(m, &s.id).unwrap_or_default();
            if typed != before {
                changes.push((s.id.clone(), typed));
            }
        }
        for (id, value) in &changes {
            if let Err(e) = self.manager.env.set_setting(m, id, value) {
                self.forms.error = Some(e);
                return;
            }
        }
        if !changes.is_empty() {
            self.forget_delivery();
        }
        self.manager.acct.status_asked.remove(&m.id);
        self.close_settings();
        self.note = Some((
            true,
            if changes.is_empty() { format!("{}: nothing changed.", m.name) } else { format!("Saved the settings of {}.", m.name) },
        ));
        self.manager.module_changed(&m.id);
    }
}

#[cfg(test)]
mod tests;
