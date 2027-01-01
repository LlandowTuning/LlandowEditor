//! Search and batch export operate on the saved versions in the current
//! filtered list. No writable project handles are passed to background workers.
use super::{Action, Browser};
use crate::app::background::Background;
use crate::windows::pairing::{Purpose, Request, SavedVersion};
use eframe::egui;
use le_core::project::versions::consolidate::Consolidation;
use le_ui::dialog;
use search::{Hit, Mode, Query, Results};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::Duration;

mod activity;
mod batch;
mod binaries;
mod clients;
mod consolidate;
mod list_csv;
mod metadata;
mod runner;
mod search;
pub(super) use binaries::Binaries;
mod update;
pub use search::SavedMatches;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::two_memories as two_memories_for_test;

#[derive(Default)]
struct Progress {
    count: AtomicUsize,
    cancelled: AtomicBool,
}

impl Progress {
    fn step(&self, n: usize) -> Result<(), String> {
        self.count.store(n, Ordering::Relaxed);
        if self.cancelled.load(Ordering::Relaxed) { Err("Stopped.".into()) } else { Ok(()) }
    }
}

enum Outcome {
    Hits(Results),
    Plan(batch::Plan),
    Consolidation(Consolidation),
    Metadata(metadata::Plan),
    Activity(activity::Activity),
    Csv(String),
    Updated(Vec<String>),
}

/// Draw the job window, and have the list read the projects a job changed.
pub(crate) fn show_job(ctx: &egui::Context, mut browser: Option<&mut Browser>) {
    for path in runner::show(ctx) {
        if let Some(browser) = browser.as_deref_mut() {
            browser.project_changed(&path);
        }
    }
    update::show(ctx);
}

struct Job {
    progress: Arc<Progress>,
    total: usize,
    label: &'static str,
    rx: Background<Result<Outcome, String>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.progress.cancelled.store(true, Ordering::Relaxed);
    }
}

pub(super) struct Library {
    clients: clients::Directory,
    paths: Vec<PathBuf>,
    reference: Option<(PathBuf, Option<String>)>,
    reference_name: String,
    /// The reference as a version to open: its project may be unreadable.
    reference_version: Option<SavedVersion>,
    /// An editor is open, to compare with or import into.
    editor_open: bool,
    /// The project and version of that editor, when it is known which one it is.
    target: Option<String>,
    reference_elements: Vec<(String, String)>,
    query: Query,
    hits: Vec<Hit>,
    errors: Vec<String>,
    problem: Option<String>,
    report: Vec<String>,
    folder: Option<PathBuf>,
    template: String,
    plan: Option<batch::Plan>,
    consolidation: Option<Consolidation>,
    edit: metadata::Edit,
    metadata: Option<metadata::Plan>,
    activity: Option<activity::Activity>,
    refresh: bool,
    accepted: bool,
    searched: bool,
    job: Option<Job>,
    /// The fingerprints of the projects folder, when the list has them.
    fingerprints: Option<super::fingerprints::View>,
    /// Projects the fingerprint pass still has to look at, while it runs.
    fingerprinting: Option<usize>,
    /// Projects the last search left out because they had no fingerprints yet.
    waiting: usize,
    /// How the last search narrowed its answer down, when it did.
    note: Option<String>,
}

impl Browser {
    pub(super) fn open_library(&mut self, ctx: &egui::Context, batch: bool) {
        self.rows();
        let paths = self.rows.iter().filter_map(|i| self.entry_path(&self.index.entries[*i])).collect();
        let reference = self.selected_path().map(|p| (p, self.at_version.clone()));
        let reference_name = self
            .selected_entry()
            .map(|e| {
                let v = e.summary.as_ref().and_then(|s| s.versions.iter().find(|v| Some(&v.version_id) == self.at_version.as_ref()));
                format!("{} · {}", e.name(), v.map_or("Original", |v| v.name.as_str()))
            })
            .unwrap_or_default();
        let reference_elements = self
            .selected_entry()
            .and_then(|e| e.summary.as_ref())
            .map(|s| s.elements.iter().map(|e| (e.element_id.clone(), e.name.clone())).collect())
            .unwrap_or_default();
        let reference_version = self.selected_entry().and_then(|e| e.summary.as_ref()).and_then(|s| {
            let (root, version) = reference.clone()?;
            Some(SavedVersion { root, version: version.unwrap_or_else(|| s.original_version_id.clone()), element: None })
        });
        let mode = if batch { Mode::Versions } else { Mode::Maps };
        let mut lib = Library {
            clients: self.root.clone().map(clients::Directory::open).unwrap_or_default(),
            paths,
            reference,
            reference_name,
            reference_version,
            editor_open: false,
            target: None,
            reference_elements,
            query: Query { mode, ..Default::default() },
            hits: Vec::new(),
            errors: Vec::new(),
            report: Vec::new(),
            problem: None,
            folder: None,
            template: "{n} - {project} - {version}".into(),
            plan: None,
            consolidation: None,
            edit: Default::default(),
            metadata: None,
            activity: None,
            refresh: false,
            accepted: false,
            searched: false,
            job: None,
            fingerprints: self.fingerprints.as_ref().map(|pass| pass.view(self.index.clone())),
            fingerprinting: None,
            waiting: 0,
            note: None,
        };
        if batch {
            lib.search(ctx);
        }
        self.library = Some(lib);
    }

    pub(super) fn show_library(&mut self, ctx: &egui::Context) -> Option<Action> {
        let lib = self.library.as_mut()?;
        lib.editor_open = !self.open_editors.is_empty();
        let target = self.pair_target.and_then(|id| self.open_editors.iter().find(|e| e.id == id));
        lib.target = target.map(|e| format!("{} · {}", e.project, e.version));
        lib.fingerprinting = self.fingerprints.as_ref().and_then(|pass| pass.left());
        if let Some(view) = &mut lib.fingerprints {
            view.follow(&self.index);
        }
        lib.poll(ctx);
        let mut open = true;
        let mut action = None;
        let height = (ctx.content_rect().height() - 110.).clamp(200., 650.);
        dialog::window(ctx, "Search versions and batch export").open(&mut open).resizable(true).default_size([945., height]).show(
            ctx,
            |ui| {
                egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                    if let Some(job) = &lib.job {
                        let n = job.progress.count.load(Ordering::Relaxed);
                        ui.label(format!("{} · {n} of {}", job.label, job.total));
                        ui.add(egui::ProgressBar::new(n as f32 / job.total.max(1) as f32));
                        if dialog::secondary(ui, "Stop", true).clicked() {
                            job.progress.cancelled.store(true, Ordering::Relaxed);
                        }
                    } else if lib.activity.is_some() {
                        lib.activity_ui(ui);
                    } else if lib.metadata.is_some() {
                        lib.metadata_ui(ui);
                    } else if lib.consolidation.is_some() {
                        lib.consolidation_ui(ui);
                    } else if lib.plan.is_some() {
                        lib.preview_ui(ui);
                    } else {
                        action = lib.contents(ui);
                    }
                    if let Some(why) = &lib.problem {
                        ui.colored_label(ui.visuals().error_fg_color, why);
                    }
                });
            },
        );
        let refresh = std::mem::take(&mut lib.refresh);
        if !open {
            self.library = None;
        }
        if refresh {
            self.refresh();
        }
        action
    }
}

impl Library {
    fn start(
        &mut self,
        ctx: &egui::Context,
        label: &'static str,
        total: usize,
        work: impl FnOnce(&Progress) -> Result<Outcome, String> + Send + 'static,
    ) {
        self.problem = None;
        let progress = Arc::new(Progress::default());
        let worker = Arc::clone(&progress);
        let rx = Background::spawn(ctx, "lt-library", move || work(&worker));
        self.job = Some(Job { progress, total, label, rx });
    }
    fn reset(&mut self) {
        self.hits.clear();
        self.errors.clear();
        self.report.clear();
        self.problem = None;
        self.searched = false;
        self.accepted = false;
        self.waiting = 0;
        self.note = None;
    }
    fn search(&mut self, ctx: &egui::Context) {
        self.reset();
        let paths = self.paths.clone();
        let query = self.query.clone();
        let reference = self.reference.clone();
        let fingerprints = self.fingerprints.clone();
        self.start(ctx, "Reading saved projects", paths.len(), move |progress| {
            search::search(paths, query, reference, fingerprints, progress).map(Outcome::Hits)
        });
    }
    fn poll(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        let Some(result) = job.rx.answer("The library worker stopped.") else {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        };
        self.job = None;
        match result {
            Ok(Outcome::Hits(found)) => {
                self.hits = found.hits;
                self.errors = found.errors;
                self.waiting = found.waiting;
                self.note = found.note;
                self.searched = true;
            }
            Ok(Outcome::Activity(activity)) => self.activity = Some(activity),
            Ok(Outcome::Csv(message)) => {
                if let Some(activity) = self.activity.as_mut() {
                    activity.output = Some(message);
                }
            }
            Ok(Outcome::Metadata(plan)) => self.metadata = Some(plan),
            Ok(Outcome::Consolidation(plan)) => self.consolidation = Some(plan),
            Ok(Outcome::Updated(report)) => {
                self.report = report;
                self.refresh = true;
                for h in &mut self.hits {
                    h.selected = false;
                }
            }
            Ok(Outcome::Plan(plan)) => {
                self.plan = Some(plan);
                self.accepted = false;
            }
            Err(e) => self.problem = Some(e),
        }
    }
    fn contents(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        ui.label(format!("{} projects from the filtered list · saved versions only · all memory elements", self.paths.len()));
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            if dialog::secondary(ui, "Job activity…", !self.paths.is_empty()).clicked() {
                self.load_activity(ui.ctx(), None);
            }
            for mode in Mode::ALL {
                if ui.selectable_value(&mut self.query.mode, mode, mode.label()).changed() {
                    self.query = Query { mode, ..Default::default() };
                    changed = true;
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            match self.query.mode {
                Mode::Maps => {
                    changed |= field(ui, "Name, symbol or ID", &mut self.query.text, 160.);
                    changed |= ui.checkbox(&mut self.query.changed, "Changed from Original").changed();
                    changed |= field(ui, "Min", &mut self.query.min, 66.);
                    changed |= field(ui, "Max", &mut self.query.max, 66.);
                    changed |= field(ui, "Unit", &mut self.query.unit, 62.);
                }
                Mode::Bytes => {
                    changed |= field(ui, "Pattern, e.g. 1F ?? 03", &mut self.query.text, 180.);
                }
                Mode::Similar => {
                    if self.reference.is_some() {
                        ui.label(format!("Reference · {}", self.reference_name));
                        if self.reference_elements.len() > 1 {
                            let selected = self.query.reference_element.get_or_insert_with(|| self.reference_elements[0].0.clone());
                            let text = self.reference_elements.iter().find(|(id, _)| id == selected).map_or("", |(_, name)| name.as_str());
                            egui::ComboBox::from_id_salt("reference-element").selected_text(text).show_ui(ui, |ui| {
                                for (id, name) in &self.reference_elements {
                                    changed |= ui.selectable_value(selected, id.clone(), name).changed();
                                }
                            });
                        }
                        changed |= field(ui, "Start (hex)", &mut self.query.start, 79.);
                        changed |= field(ui, "End (exclusive)", &mut self.query.end, 79.);
                    } else {
                        ui.label("Select a reference version in Projects and reopen this window.");
                    }
                }
                Mode::Duplicates => {
                    ui.label("Identical saved images grouped by SHA-256.");
                }
                Mode::Versions => {}
            }
            if changed {
                self.reset();
            }
            if dialog::primary(
                ui,
                "Search saved versions",
                !self.paths.is_empty() && (self.query.mode != Mode::Similar || self.reference.is_some()),
            )
            .clicked()
            {
                self.search(ui.ctx());
            }
        });
        if self.query.mode == Mode::Maps {
            ui.weak("Searches enabled maps using displayed definition values. A changed breakpoint also counts as a change.");
        } else if self.query.mode == Mode::Similar {
            ui.weak("Exact copies first. Other scores use the same byte offsets in each file. Blank limits use the whole reference.");
        }
        let fingerprinted = self.fingerprints.is_some() && matches!(self.query.mode, Mode::Duplicates | Mode::Similar);
        if let Some(left) = self.fingerprinting.filter(|_| fingerprinted) {
            ui.weak(format!(
                "The library is still being fingerprinted, {} left. Until that has finished, the results may be incomplete.",
                super::fingerprints::projects(left)
            ));
        }
        if !self.searched {
            return None;
        }
        ui.separator();
        if self.waiting > 0 {
            let verb = if self.waiting == 1 { "is" } else { "are" };
            ui.colored_label(
                crate::theme::pal().warning(),
                format!(
                    "{} {verb} not fingerprinted yet and left out, so these results may be incomplete. Search again when fingerprinting has finished.",
                    super::fingerprints::projects(self.waiting)
                ),
            );
        }
        if let Some(note) = &self.note {
            ui.weak(note);
        }
        if !self.errors.is_empty() {
            ui.collapsing(format!("{} items could not be read", self.errors.len()), |ui| lines(ui, &self.errors));
        }
        if !self.report.is_empty() {
            ui.strong("Results");
            lines(ui, &self.report);
        }
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{} saved images found", self.hits.len()));
            for (label, value) in [("Select all", true), ("Clear selection", false)] {
                if ui.small_button(label).clicked() {
                    for h in &mut self.hits {
                        h.selected = value;
                    }
                }
            }
            if ui.small_button("Select Originals").clicked() {
                for h in &mut self.hits {
                    h.selected = h.original;
                }
            }
        });
        let comparable = self.reference_version.is_some() || self.editor_open;
        // Named, so that it is clear which project an import goes into.
        let into = self.target.clone().unwrap_or_else(|| "the editor used last".into());
        if !self.hits.is_empty() {
            ui.weak(match &self.reference_version {
                Some(_) => format!("Compare with this opens a result beside {}. Use as donor imports into {into}.", self.reference_name),
                None if self.editor_open => format!("Compare with this and Use as donor work with {into}."),
                None => "To compare a result, select a version in Projects and reopen this window, or open an editor.".into(),
            });
        }
        let donor_tip = format!("Open this version and choose its maps to import into {into}");
        egui::ScrollArea::vertical().id_salt("version-hits").max_height(265.).auto_shrink([false, true]).show_rows(
            ui,
            ui.spacing().interact_size.y.max(25.),
            self.hits.len(),
            |ui, rows| {
                for i in rows {
                    let h = &mut self.hits[i];
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            let title = title(h);
                            ui.checkbox(&mut h.selected, "").on_hover_text(format!("Select {title}"));
                            let width = (ui.available_width() - 330.).max(125.);
                            ui.add_sized([width * 0.40, 24.], egui::Label::new(&title).truncate())
                                .on_hover_text(h.path.display().to_string());
                            ui.add_sized([width * 0.58, 24.], egui::Label::new(&h.reason).truncate())
                                .on_hover_text(format!("{}\n{}", h.reason, h.hash));
                            let itself = self.reference_version.as_ref().is_some_and(|r| r.root == h.path && r.version == h.version_id);
                            for (label, purpose, enabled, tip) in [
                                (
                                    "Compare with this",
                                    Purpose::Compare,
                                    comparable && !itself,
                                    if itself { "This is the reference version" } else { "Open both versions in the compare window" },
                                ),
                                ("Use as donor", Purpose::Donor, self.editor_open, donor_tip.as_str()),
                            ] {
                                let button = ui.add_enabled(enabled, egui::Button::new(label).small());
                                if !button.on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
                                    continue;
                                }
                                match batch::open_saved(h) {
                                    Ok(_) => action = Some(pair(h, purpose, self.reference_version.as_ref(), &self.query)),
                                    Err(why) => self.problem = Some(why),
                                }
                            }
                            if ui.small_button("Open match").clicked() {
                                match batch::open_saved(h) {
                                    Ok(_) => {
                                        action = Some(if h.multiple || h.targets.is_some() {
                                            Action::OpenVersionElement(
                                                h.path.clone(),
                                                h.version_id.clone(),
                                                h.element_id.clone(),
                                                h.targets.clone(),
                                            )
                                        } else {
                                            Action::OpenAt(h.path.clone(), h.version_id.clone())
                                        })
                                    }
                                    Err(why) => self.problem = Some(why),
                                }
                            }
                        })
                    });
                }
            },
        );
        if !self.hits.is_empty() {
            self.project_tools(ui);
            self.batch_ui(ui);
        }
        action
    }

    fn batch_ui(&mut self, ui: &mut egui::Ui) {
        let n = self.hits.iter().filter(|h| h.selected).count();
        ui.separator();
        ui.strong(format!("Batch export · {n} selected"));
        ui.horizontal_wrapped(|ui| {
            if dialog::secondary(ui, "Destination…", true).clicked()
                && let Some(path) = rfd::FileDialog::new().set_title("Batch export destination").pick_folder()
            {
                self.folder = Some(path);
            }
            if let Some(path) = &self.folder {
                ui.label(path.display().to_string());
            }
        });
        ui.horizontal_wrapped(|ui| {
            field(ui, "File template", &mut self.template, 300.);
            ui.label(".bin");
            if dialog::primary(ui, "Preview batch", n > 0 && self.folder.is_some()).clicked()
                && let Some(folder) = self.folder.clone()
            {
                let hits = self.hits.iter().filter(|h| h.selected).cloned().collect();
                let template = self.template.clone();
                self.start(ui.ctx(), "Reviewing saved images", n, move |progress| {
                    batch::preview(hits, &folder, &template, progress).map(Outcome::Plan)
                });
            }
        });
        ui.weak(
            "Placeholders include {project}, {version}, {element}, {hash}, {id} and {n}. Each binary includes a separate JSON receipt.",
        );
    }
    fn preview_ui(&mut self, ui: &mut egui::Ui) {
        let Some(plan) = self.plan.as_mut() else { return };
        ui.heading(format!("Preview · {} of {} selected", plan.count(), plan.items.len()));
        if let Some(folder) = plan.items.first().and_then(|i| i.output.parent()) {
            ui.label(folder.display().to_string());
        }
        ui.label("Only saved bytes are exported. Built-in checks run here and on readback. No corrections, plugins or online requests run in a batch.");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Select clean only").on_hover_text("Select only verified images without findings or conflicts.").clicked() {
                plan.select_clean();
                self.accepted = false;
            }
            if ui.button("Select all").clicked() {
                for item in &mut plan.items {
                    item.included = true;
                }
                self.accepted = false;
            }
        });
        egui::ScrollArea::vertical().id_salt("preview-outputs").max_height(320.).show(ui, |ui| {
            for (i, item) in plan.items.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    let title = format!("{} → {}", title(&item.hit), item.output.file_name().unwrap_or_default().to_string_lossy());
                    ui.horizontal_wrapped(|ui| {
                        if ui.checkbox(&mut item.included, title).changed() {
                            self.accepted = false;
                        }
                        if item.duplicate {
                            ui.weak("Duplicate image");
                        }
                        if let Some(problem) = &item.problem {
                            ui.colored_label(ui.visuals().error_fg_color, problem);
                        }
                    });
                    if let Some(inspection) = &item.inspection {
                        use le_core::project::receipts::checksum_summary;
                        let review = &inspection.report;
                        let count = review.findings.values().map(|g| g.count).sum::<usize>();
                        let summary = checksum_summary(&inspection.methods);
                        let label = format!(
                            "{} findings · checksums {summary} · {} changed bytes · {} changed maps · {} unmapped bytes",
                            count, review.changed_bytes, review.changed_maps, review.unmapped_bytes
                        );
                        let color = if item.clean() { crate::theme::pal().success() } else { crate::theme::pal().warning() };
                        ui.collapsing(egui::RichText::new(label).color(color), |ui| {
                            if let Some(c) = review.coverage {
                                ui.label(format!(
                                    "Checksum changes · {} covered · {} uncovered · {} storage bytes",
                                    c.covered, c.uncovered, c.storage
                                ));
                                if c.uncertain {
                                    ui.label("Counts are provisional. Check provider availability and block ranges.");
                                }
                            } else {
                                ui.label("No checksum blocks configured for this memory.");
                            }
                            for method in &inspection.methods {
                                ui.label(format!("{} · {} · {}", method.block, method.method_id, method.state));
                            }
                            for (&kind, group) in &review.findings {
                                ui.strong(format!("{} ({})", crate::project::formats_io::finding_label(kind), group.count));
                                for (offset, detail) in &group.examples {
                                    let start = offset.map(|at| format!("0x{at:08X} · ")).unwrap_or_default();
                                    ui.label(format!("{start}{detail}"));
                                }
                            }
                        });
                    }
                    ui.separator();
                });
            }
        });
        if !plan.ready() {
            ui.colored_label(
                ui.visuals().error_fg_color,
                "Select at least one image and deselect any conflicts. No existing files will be replaced.",
            );
        }
        ui.checkbox(&mut self.accepted, "I accept that some checksums may be wrong or unchecked");
        let ready = plan.ready() && self.accepted;
        ui.horizontal_wrapped(|ui| {
            if dialog::secondary(ui, "Back", true).clicked() {
                self.plan = None;
            }
            if dialog::primary(ui, "Export selected binaries", ready).clicked() {
                // The reviewed preview is kept while another job is in the way.
                self.problem = runner::refusal(ui.ctx());
                if self.problem.is_none()
                    && let Some(plan) = self.plan.take()
                {
                    self.report.clear();
                    self.accepted = false;
                    for h in &mut self.hits {
                        h.selected = false;
                    }
                    self.problem = batch::write(ui.ctx(), plan).err();
                }
            }
        });
    }
}

/// Put a result beside the reference, or import from it into the open editor.
fn pair(h: &Hit, purpose: Purpose, reference: Option<&SavedVersion>, query: &Query) -> Action {
    let with = reference.filter(|_| purpose == Purpose::Compare).map(|r| {
        // Similar images are measured against one memory of the reference.
        let element = query.reference_element.clone().filter(|_| query.mode == Mode::Similar);
        SavedVersion { element, ..r.clone() }
    });
    let result = SavedVersion { root: h.path.clone(), version: h.version_id.clone(), element: Some(h.element_id.clone()) };
    Action::PairVersions(Box::new(Request { result, with, purpose }))
}

fn title(h: &Hit) -> String {
    if h.multiple { format!("{} · {} · {}", h.project, h.version, h.element_name) } else { format!("{} · {}", h.project, h.version) }
}

fn field(ui: &mut egui::Ui, label: &str, value: &mut String, width: f32) -> bool {
    let label = ui.label(label);
    ui.add(egui::TextEdit::singleline(value).desired_width(width)).labelled_by(label.id).changed()
}
fn lines(ui: &mut egui::Ui, rows: &[String]) {
    egui::ScrollArea::vertical().id_salt("library-messages").max_height(125.).show_rows(ui, 22., rows.len(), |ui, indices| {
        for i in indices {
            ui.add(egui::Label::new(&rows[i]).truncate()).on_hover_text(&rows[i]);
        }
    });
}
