use super::*;
use crate::EditorWindow;
use crate::app::background::Background;
use eframe::egui;
use le_core::project::Summary;
use le_ui::dialog;

fn describe(info: &LogInfo) -> String {
    let unit = if info.channels == 1 { "channel" } else { "channels" };
    let mut summary = format!("{} · {} {unit} · {:.2} s", info.format, info.channels, info.duration_ms as f64 / 1000.);
    if let Some(start) = info.start_utc_ms {
        let stamp = le_core::project::fsio::format_utc(start.div_euclid(1000));
        summary.push_str(&format!(" · {} UTC", crate::kit::plain_time(&stamp)));
    }
    summary
}

/// Draw only metadata. Loading and verifying samples is an explicit action.
pub(crate) fn list(
    ui: &mut egui::Ui,
    root: &Path,
    summary: &Summary,
    files: &[Attachment],
    selected: Option<&str>,
    element: Option<&str>,
    writable: bool,
) -> Option<Request> {
    let mut action = None;
    let row = |ui: &mut egui::Ui, a: &Attachment, action: &mut Option<Request>| {
        let Some(log) = &a.log else { return };
        let version =
            summary.versions.iter().find(|v| Some(&v.version_id) == a.version_id.as_ref()).map_or("Missing version", |v| v.name.as_str());
        let memory = summary.elements.iter().find(|e| e.element_id == log.element_id).map_or("Missing memory", |e| e.name.as_str());
        ui.push_id(&a.attachment_id, |ui| {
            ui.separator();
            ui.add(egui::Label::new(egui::RichText::new(&log.info.original_name).strong()).truncate())
                .on_hover_text(format!("{}\nNative log · {}\nSHA-256 · {}", log.info.original_name, a.file_name, a.sha256));
            ui.label(format!("{version} · {memory} · {}", short(&log.binary_sha256)))
                .on_hover_text(format!("Tested binary SHA-256\n{}", log.binary_sha256));
            ui.weak(describe(&log.info));
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("Analyse")
                    .on_hover_text("Verify the saved binary and open this log. A different working image stays separate.")
                    .clicked()
                {
                    *action = Some(Request::existing(root, a, false));
                }
                if ui
                    .add_enabled(writable, egui::Button::new("Change binary…"))
                    .on_hover_text("Review the saved version and memory associated with this run.")
                    .clicked()
                {
                    *action = Some(Request::existing(root, a, true));
                }
            });
        });
    };
    if ui
        .add_enabled(writable, egui::Button::new("Add log…"))
        .on_hover_text("Convert a recording locally and choose the saved binary tested.")
        .clicked()
    {
        action = Request::pick(root, selected, element);
    }
    if !files.iter().any(Attachment::is_project_log) {
        ui.weak("Add a recording and choose the binary you tested.");
    }
    let mut filter = false;
    if let Some(version) = selected.and_then(|id| summary.versions.iter().find(|v| v.version_id == id))
        && files.iter().any(|a| a.is_project_log() && a.version_id.as_deref() != selected)
    {
        let key = ui.scope_id().with(("tested-version-filter", &summary.project_id));
        filter = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
        if ui.checkbox(&mut filter, format!("Only {}", version.name)).changed() {
            ui.data_mut(|d| d.insert_temp(key, filter));
        }
        if filter && !files.iter().any(|a| a.is_project_log() && a.version_id.as_deref() == selected) {
            ui.weak("No native logs for this version.");
        }
    }
    let rows = |ui: &mut egui::Ui, action: &mut Option<Request>| {
        for priority in [true, false] {
            if filter && !priority {
                break;
            }
            for a in files.iter().rev().filter(|a| a.is_project_log() && (selected == a.version_id.as_deref()) == priority) {
                row(ui, a, action);
            }
        }
        for a in files.iter().filter(|a| {
            a.kind.is_empty() && (!filter || a.version_id.as_deref() == selected) && super::super::versions::is_log(&a.file_name)
        }) {
            ui.push_id(&a.attachment_id, |ui| {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(writable, egui::Button::new("Convert…"))
                        .on_hover_text("Keep the linked source and create a native project log.")
                        .clicked()
                    {
                        *action = Some(Request::existing(root, a, true));
                    }
                    ui.label(format!("Linked · {}", a.file_name));
                });
                ui.weak("Linked file · check the tested version before adding");
            });
        }
    };
    egui::ScrollArea::vertical().id_salt("log-list").max_height(311.).auto_shrink([false, true]).show(ui, |ui| rows(ui, &mut action));
    action
}

#[derive(Default)]
pub(crate) struct Panel {
    library: Option<Library>,
    pending: Option<Background<Result<Ready, String>>>,
    review: Option<Review>,
    message: Option<String>,
}

struct Library {
    root: PathBuf,
    rows: Vec<Attachment>,
}

impl Panel {
    pub(crate) fn start(&mut self, ctx: &egui::Context, request: Request) {
        if self.pending.is_some() || self.review.is_some() {
            self.message = Some("Finish the current recording review first.".into());
            return;
        }
        self.message = None;
        self.pending = Some(Background::spawn(ctx, "project-log", move || request.prepare()));
    }
    pub(crate) fn refresh(&mut self, p: &Project) {
        if self.library.as_ref().is_some_and(|list| list.root == p.root()) {
            self.load_library(p);
        }
    }
    fn load_library(&mut self, p: &Project) {
        match p.attachments() {
            Ok(rows) => self.library = Some(Library { root: p.root().to_owned(), rows }),
            Err(e) => {
                self.library = None;
                self.message = Some(e.to_string());
            }
        }
    }
}

pub(super) enum Decision {
    Save,
    JustOpen,
    Cancel,
}

impl BinaryTarget {
    pub(crate) fn draw(&mut self, ui: &mut egui::Ui) {
        ui.strong("Which saved binary was tested?");
        ui.weak("Unsaved edits are excluded. Save a new version first if you tested a modified draft.");
        let w = ui.available_width().min(460.);
        self.binary_check(ui);
        let version_label = ui.label("Saved version");
        egui::ComboBox::from_id_salt("tested-version")
            .width(w)
            .selected_text(self.selected().map_or("Choose saved version…", |v| &v.name))
            .show_ui(ui, |ui| {
                for v in &self.choices {
                    if let Some(check) = &self.check
                        && !v.elements.iter().any(|m| check.matches(m))
                    {
                        continue;
                    }
                    ui.selectable_value(&mut self.version, Some(v.id.clone()), format!("{} · {}", v.name, short(&v.id)));
                }
            })
            .response
            .labelled_by(version_label.id);
        self.normalize();
        let element_label = ui.label("Memory");
        egui::ComboBox::from_id_salt("tested-element")
            .width(w)
            .selected_text(self.memory().map_or("Choose memory…", |m| &m.name))
            .show_ui(ui, |ui| {
                if let Some(v) = self.choices.iter().find(|v| Some(&v.id) == self.version.as_ref()) {
                    for m in &v.elements {
                        if let Some(check) = &self.check
                            && !check.matches(m)
                        {
                            continue;
                        }
                        ui.selectable_value(&mut self.element, Some(m.id.clone()), format!("{} · {}", m.name, short(&m.sha)));
                    }
                }
            })
            .response
            .labelled_by(element_label.id);
        if let Some(m) = self.memory() {
            ui.horizontal_wrapped(|ui| {
                ui.weak("Binary SHA-256");
                ui.monospace(short(&m.sha)).on_hover_text(&m.sha);
                if ui.small_button("Copy hash").clicked() {
                    ui.ctx().copy_text(m.sha.clone());
                }
            });
        }
    }
}

impl Review {
    fn refresh_versions(&mut self, ctx: &egui::Context) {
        let Some(previous) = self.target.confirmed() else { return };
        let root = self.root.clone();
        let project_id = self.project_id.clone();
        let matched = self.target.check.is_some();
        self.retry =
            Retry::Checking(Background::spawn(ctx, "refresh-tested-binary", move || Retry::refresh(&root, &project_id, previous, matched)));
    }

    pub(super) fn draw(&mut self, ctx: &egui::Context) -> Option<Decision> {
        if let Retry::Checking(job) = &self.retry
            && let Some(result) = job.answer("Could not refresh the tested binary.")
        {
            self.retry = match result {
                Ok((name, target)) => {
                    self.project_name = name;
                    self.target = target;
                    if self.target.can_associate() { Retry::Ready } else { Retry::Changed }
                }
                Err(e) => Retry::Unavailable(e),
            };
        }
        let mut action = None;
        let change = matches!(self.change.as_ref(), Change::Reassign(_));
        let modal = dialog::modal(ctx, egui::Id::unique("associate-tested-binary")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 72.).clamp(260., 510.));
            ui.heading(if change { "Change tested binary" } else { "Add recording to project" });
            ui.label(&self.project_name);
            ui.separator();
            match self.change.as_ref() {
                Change::New(info, bytes) => {
                    ui.strong(&info.original_name);
                    ui.label(describe(info));
                    ui.weak(format!("Native .ltlog · {:.2} MiB · Original file stays in place", bytes.len() as f64 / 1048576.));
                }
                Change::Reassign(a) => {
                    if let Some(log) = &a.log {
                        ui.strong(&log.info.original_name);
                        ui.label(format!("Previously linked binary · {}", short(&log.binary_sha256))).on_hover_text(&log.binary_sha256);
                    }
                    ui.weak("This changes the association for this recording only. The recorded data stays unchanged.");
                }
            }
            ui.separator();
            match &self.retry {
                Retry::Checking(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Refreshing saved versions and checking the tested binary…");
                    });
                }
                Retry::Unavailable(e) => {
                    ui.colored_label(ui.visuals().warn_fg_color, e);
                    if ui.button("Refresh versions").clicked() {
                        self.refresh_versions(ctx);
                    }
                }
                Retry::Changed if !self.target.can_associate() => {
                    ui.colored_label(ui.visuals().warn_fg_color, "The tested binary changed or is no longer available. Choose it again.");
                }
                _ => {}
            }
            ui.add_enabled_ui(!self.retry.blocked(), |ui| self.target.draw(ui));
            if !self.warnings.is_empty() {
                egui::ScrollArea::vertical().max_height(90.).show(ui, |ui| {
                    for w in &self.warnings {
                        ui.colored_label(ui.visuals().warn_fg_color, w);
                    }
                });
            }
            ui.checkbox(&mut self.open, "Open in Analyser after saving");
            dialog::actions(ui, |ui| {
                let ready = !self.retry.blocked() && self.target.can_associate();
                if dialog::primary(ui, if change { "Change association" } else { "Add to project" }, ready).clicked() {
                    action = Some(Decision::Save);
                }
                if self.source.is_some() && dialog::secondary(ui, "Open only", true).clicked() {
                    action = Some(Decision::JustOpen);
                }
                if dialog::secondary(ui, "Cancel", true).clicked() {
                    action = Some(Decision::Cancel);
                }
            });
        });
        action.or_else(|| modal.should_close().then_some(Decision::Cancel))
    }
}

impl EditorWindow {
    pub(crate) fn show_recordings(&mut self) {
        if let Some(p) = self.project.as_ref() {
            self.logs.load_library(p);
        } else if let Some(path) = rfd::FileDialog::new()
            .set_title("Open recording")
            .add_filter("Recorded logs", super::super::drop_in::LOG_EXTENSIONS)
            .pick_file()
        {
            self.maps.open_analyser(Some(&path), None);
        }
    }

    pub(crate) fn open_recording(&mut self, path: PathBuf) {
        let open = self.workspace.enabled && self.workspace.page == crate::workspace::Page::OpenProjects && !self.workspace.manage_windows;
        let browsing =
            if self.workspace.enabled { open || self.workspace.page == crate::workspace::Page::Projects } else { self.screen.browsing() };
        let browser = if open { &self.workspace.open_list } else { &self.browser };
        if browsing && let Some((root, version)) = browser.as_ref().and_then(|b| b.recording_target()) {
            self.logs.start(&self.ctx, Request::file(&root, version, None, path));
        } else if !browsing && let Some(p) = self.project.as_ref().filter(|p| p.is_writable()) {
            self.logs.start(
                &self.ctx,
                Request::file(p.root(), Some(&p.versions().working_base_version_id), Some(&p.active_element().element_id), path),
            );
        } else {
            self.maps.open_analyser(Some(&path), None);
        }
    }

    pub(crate) fn refresh_recordings(&mut self, root: &Path) {
        if let Some(browser) = &mut self.browser {
            browser.project_changed(root);
        }
        if let Some(p) = &self.project {
            self.maps.refresh_project_log(p);
            self.logs.refresh(p);
        }
        if self.session.managed {
            self.asks.push(crate::windows::Ask::AttachmentsChanged(root.to_owned()));
        }
    }

    pub(crate) fn log_saved(&mut self, write: &Write, result: Result<Attachment, String>) {
        let a = match result {
            Ok(a) => a,
            Err(e) => {
                if let Some(review) = &mut self.logs.review {
                    review.refresh_versions(&self.ctx);
                }
                self.logs.message = Some(format!(
                    "Could not save the project log. {e}\n\nThe recording is still ready. Check the tested binary and try again."
                ));
                return;
            }
        };
        self.logs.review = None;
        self.refresh_recordings(&write.root);
        self.versions.refresh();
        if write.open {
            self.logs.start(&self.ctx, Request::existing(&write.root, &a, false));
        } else {
            self.logs.message = Some(format!("{} is associated with the tested binary {}.", a.file_name, short(&write.sha)));
        }
    }

    fn save_recording(&mut self, write: Write) {
        let result = if let Some(p) = self.project.as_mut().filter(|p| crate::app::session::same_path(&write.root, p.root())) {
            write.save(p)
        } else if self.workspace.enabled {
            self.asks.push(crate::windows::Ask::SaveProjectLog(Box::new(write)));
            return;
        } else {
            write.save_closed()
        };
        self.log_saved(&write, result);
    }

    fn launch_recording(&mut self, log: Verified) -> Result<(), String> {
        // Verification ran on a worker. A sibling can change the attachment
        // before the result is picked up, even with the same binary in view.
        if let Some(p) = &self.project
            && log.recording.same_project(p)
            && !log.recording.registered(p)
        {
            return Err("The recording association changed. Check the tested binary and open the recording again.".into());
        }
        if self.project.as_ref().is_some_and(|p| log.matches_editor(p, self.grid.image.data())) {
            self.maps.open_project_log(log.path, log.recording, log.label);
        } else {
            log.standalone()?;
            if self.project.is_some() {
                self.logs.message = Some(format!(
                    "Opened {} in a separate analyser. The working image differs from the tested binary. No maps were linked.",
                    log.label
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn project_logs_ui(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.logs.pending {
            match rx.answer("Recording worker stopped unexpectedly.") {
                Some(result) => {
                    self.logs.pending = None;
                    match result {
                        Ok(Ready::Open(log)) => {
                            if let Err(e) = self.launch_recording(log) {
                                self.logs.message = Some(e);
                            }
                        }
                        Ok(Ready::Review(r)) => self.logs.review = Some(r),
                        Err(e) => self.logs.message = Some(e),
                    }
                }
                None => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(150));
                    let mut cancel = false;
                    let modal = dialog::modal(ctx, egui::Id::unique("reading-project-log")).show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Checking project and recording…");
                        });
                        cancel = dialog::secondary(ui, "Cancel", true).clicked();
                    });
                    if cancel || modal.should_close() {
                        self.logs.pending = None;
                    }
                    return;
                }
            }
        }
        if let Some(message) = self.logs.message.as_ref() {
            let mut close = false;
            let modal = dialog::modal(ctx, egui::Id::unique("data-log-notice")).show(ctx, |ui| {
                ui.set_max_width(460.);
                ui.heading("Project data logs");
                ui.label(message);
                close = dialog::primary(ui, "OK", true).clicked();
            });
            if close || modal.should_close() {
                self.logs.message = None;
            }
            return;
        }
        if let Some(review) = self.logs.review.as_mut() {
            if let Some(answer) = review.draw(ctx) {
                match answer {
                    Decision::Save => match review.accept() {
                        Ok(write) => self.save_recording(write),
                        Err(e) => self.logs.message = Some(e),
                    },
                    Decision::JustOpen => {
                        let source = review.source.take();
                        self.logs.review = None;
                        self.maps.open_analyser(source.as_deref(), None);
                    }
                    Decision::Cancel => self.logs.review = None,
                }
            }
            return;
        }
        if let Some(library) = self.logs.library.as_ref() {
            let Some(p) = self.project.as_ref().filter(|p| p.root() == library.root) else {
                self.logs.library = None;
                return;
            };
            let mut request = None;
            let mut close = false;
            let modal = dialog::modal(ctx, egui::Id::unique("project-log-library")).show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 72.).clamp(260., 510.));
                ui.heading("Data logs");
                ui.label(&p.manifest().name);
                request = list(
                    ui,
                    p.root(),
                    &p.summary(),
                    &library.rows,
                    Some(&p.versions().working_base_version_id),
                    Some(&p.active_element().element_id),
                    p.is_writable(),
                );
                dialog::actions(ui, |ui| {
                    close = dialog::secondary(ui, "Close", true).clicked();
                    if dialog::secondary(ui, "Open without saving…", true).clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .set_title("Open recording")
                            .add_filter("Recorded logs", super::super::drop_in::LOG_EXTENSIONS)
                            .pick_file()
                    {
                        self.maps.open_analyser(Some(&path), None);
                        close = true;
                    }
                });
            });
            if close || modal.should_close() {
                self.logs.library = None;
            }
            if let Some(request) = request {
                self.logs.start(ctx, request);
            }
        }
    }
}

#[cfg(test)]
mod tests;
