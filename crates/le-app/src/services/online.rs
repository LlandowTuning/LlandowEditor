//! Online tools an account extension may offer: finding DTC tables and
//! switching codes off, checking checksums before an export, and turning a
//! flash container into binaries.
//!
//! Every call runs on a worker with its own copy of the bytes and starts only
//! from a button the user pressed. A reply for bytes or a project that has
//! changed since is dropped. Nothing is written until the user accepts it:
//! changes go through the hex view's history as one undoable step, and
//! extracted binaries are saved under a new name or opened as a new project.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use eframe::egui;
use le_core::edit::{Patch, Proposal};
use le_core::project::{self, Project};
use le_services::Services;
use le_services::export::ChecksumPreview;
use le_services::online::{
    ContainerKind, DtcFound, DtcOff, DtcScan, ExtractedContainer, ExtractedFile, FileRole, OriginalRef, UploadContext,
};
use le_ui::dialog;

use crate::app::background::{Background, Failed};
use crate::grid::HexGrid;
use crate::{chrome::icon, kit, theme::pal};

/// The largest file sent for DTC detection.
pub const DTC_MAX: usize = 32 << 20;
/// The largest container sent; a WinOLS project may be larger.
pub const CONTAINER_MAX: u64 = 64 << 20;
pub const OLS_MAX: u64 = 128 << 20;
/// The longest file name sent with a container, in bytes.
const NAME_MAX: usize = 160;
/// Changed ranges listed before "and N more".
const SHOWN_RANGES: usize = 200;

/// The project's original, if it has stock evidence for exactly its bytes.
pub fn stock_original(project: &Project) -> Result<&[u8], String> {
    let original = project.original(project.active_index()).ok_or("The project has no original.")?;
    let sha = project::fsio::sha256_hex(original);
    let file = project::checksums::load(project.root()).map_err(|e| format!("Cannot read checksum settings. {e}"))?;
    match file.evidence_in(&project.active_element().element_id, &project.manifest().elements[0].element_id) {
        Some(e) if e.source.is_stock_evidence() && e.sha256 == sha => Ok(original),
        Some(e) if e.source.is_stock_evidence() => {
            Err("The stock evidence is for another file than the project's current original.".into())
        }
        _ => Err("The project's original needs stock evidence first (set it in the Checksums window).".into()),
    }
}

/// What goes with a file of this project: its role and the vehicle, engine and
/// ECU details. The working copy is called original or modified only when the
/// project's original has stock evidence for exactly its bytes; otherwise it
/// goes as unknown.
pub fn upload_context(project: &Project, image: &[u8]) -> UploadContext {
    let details = UploadContext::details_from(&project.manifest().properties);
    let Ok(original) = stock_original(project) else { return UploadContext { details, ..UploadContext::unknown() } };
    if original == image {
        return UploadContext::original(details);
    }
    let versions = project.versions();
    let version_label =
        versions.versions.iter().find(|v| v.version_id == versions.working_base_version_id).map(|v| v.name.clone()).unwrap_or_default();
    let reference = OriginalRef {
        sha256: project::fsio::sha256_hex(original),
        length: original.len() as u64,
        changed_bytes: UploadContext::changed_bytes(original, image),
        version_label,
    };
    UploadContext::modified(reference, details)
}

/// What the user is told is sent with a file, in one sentence.
pub fn describe_context(context: &UploadContext) -> String {
    let role = match context.role {
        FileRole::Original => "as the project's original".to_string(),
        FileRole::Modified => match &context.original {
            Some(o) => {
                let differ = plural(o.changed_bytes as usize, "byte differs", "bytes differ");
                format!("as a modified file ({differ} from the original)")
            }
            None => "as a modified file".to_string(),
        },
        FileRole::Unknown => "as a file of unknown origin (the project's original has no stock evidence)".to_string(),
    };
    let details = if context.details.is_empty() {
        "no project details".to_string()
    } else {
        format!("these project details: {}", detail_list(&context.details))
    };
    format!("It is sent {role}, with {details}. Customer names and numbers are never sent.")
}

fn detail_list(details: &BTreeMap<String, String>) -> String {
    details.iter().map(|(k, v)| format!("{k} = {v}")).collect::<Vec<_>>().join(", ")
}

fn spawn<T: Send + 'static>(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Background<T> {
    Background::spawn(ctx, "lt-online", work)
}

/// A reply that has arrived, is still awaited, or will never come.
enum Polled<T> {
    Waiting,
    Lost(Failed),
    Got(T),
}

fn poll<T>(rx: &Background<T>) -> Polled<T> {
    match rx.poll() {
        Some(Ok(v)) => Polled::Got(v),
        None => Polled::Waiting,
        Some(Err(failed)) => Polled::Lost(failed),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn hex(bytes: &[u8]) -> String {
    let mut s: String = bytes.iter().take(32).map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ");
    if bytes.len() > 32 {
        s.push_str(" …");
    }
    s
}

/// Proposed byte changes, checked against `image`, as one edit.
fn as_edit(label: String, changes: &[le_services::ChecksumChange], image: &[u8]) -> Result<Proposal, String> {
    let mut patches = Vec::with_capacity(changes.len());
    for c in changes {
        let end = c.offset.checked_add(c.before.len()).ok_or("a change lies outside the file")?;
        if image.get(c.offset..end) != Some(&c.before[..]) || c.before.len() != c.after.len() {
            return Err("the proposed changes no longer match the file".into());
        }
        patches.push(Patch { offset: c.offset, before: c.before.clone(), after: c.after.clone() });
    }
    let cells = changes.iter().map(|c| c.before.iter().zip(&c.after).filter(|(a, b)| a != b).count()).sum();
    Ok(Proposal { label, patches, cells, clamped: 0, merge_key: None })
}

fn ranges_view(ui: &mut egui::Ui, id: &str, changes: &[le_services::ChecksumChange]) {
    egui::ScrollArea::both().max_height(200.0).id_salt(id).show(ui, |ui| {
        for c in changes.iter().take(SHOWN_RANGES) {
            ui.monospace(format!("0x{:08X}  {}  →  {}", c.offset, hex(&c.before), hex(&c.after)));
        }
        if changes.len() > SHOWN_RANGES {
            ui.label(format!("and {} more ranges", changes.len() - SHOWN_RANGES));
        }
    });
}

/// The online tools' windows, held by the app.
#[derive(Default)]
pub struct OnlineTools {
    pub dtc: DtcWindow,
    pub containers: ContainerWindow,
}

/// What the app does after a window was used.
pub enum Effect {
    /// Make a new project from this saved file.
    NewProject(PathBuf, Vec<u8>),
    /// Request the complete native project before any extraction has started.
    ImportProject(PathBuf),
}

impl OnlineTools {
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        grid: &mut HexGrid,
        project: Option<&Project>,
        services: Option<Services>,
        online: bool,
    ) -> Option<Effect> {
        self.dtc.show(ctx, grid, project, services.clone(), online);
        self.containers.show(ctx, services, online)
    }
}

/// Let a short file picker grow into a scrollable review as a request progresses.
fn service_window(ctx: &egui::Context, title: &str, open: &mut bool, size: [f32; 2], content: impl FnOnce(&mut egui::Ui)) {
    dialog::window(ctx, title).open(open).resizable(true).default_size(size).show(ctx, |ui| {
        ui.spacing_mut().item_spacing.y = 7.;
        egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, content);
    });
}

fn unavailable(ui: &mut egui::Ui, missing_project: bool) {
    let hint = if missing_project { "Open a project first." } else { "No online service is available. Connect an account in Plugins." };
    kit::notice(ui, icon::INFO, pal().ink, hint);
}

fn start_button(ui: &mut egui::Ui, label: &str, online: bool) -> bool {
    if !online {
        ui.weak("Connect an account to use this.");
    }
    dialog::actions(ui, |ui| dialog::primary(ui, label, online).clicked()).inner
}

fn waiting(ui: &mut egui::Ui, message: &str) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::Spinner::new().color(pal().accent));
        ui.add(egui::Label::new(message).wrap());
    });
    dialog::actions(ui, |ui| dialog::secondary(ui, "Cancel", true).clicked()).inner
}

fn upload_file(ui: &mut egui::Ui, name: &str, kind: &str, len: usize) {
    kit::detail_section(ui, Some(icon::DOCUMENT), name, |ui| {
        ui.weak(format!("{kind}, {}", plural(len, "byte", "bytes")));
    });
}

fn convert_buttons(ui: &mut egui::Ui, ready: bool) -> (bool, bool) {
    dialog::actions(ui, |ui| {
        let cancel = dialog::secondary(ui, "Cancel", true).clicked();
        (dialog::primary(ui, "Convert", ready).on_hover_text("Selected container and file name").clicked(), cancel)
    })
    .inner
}

// ---------------------------------------------------------------- DTC tables

/// Tie a reply to one memory, version, image session and working revision.
type Bound = crate::app::document::DocumentStamp;

fn bound(grid: &HexGrid, project: &Project) -> Bound {
    Bound::capture(grid, Some(project))
}

fn diagnostic_element(grid: &HexGrid, project: &Project) -> Option<String> {
    (grid.element_index == project.active_index() && project.working(grid.element_index).is_some_and(|v| v.len() == grid.image.len()))
        .then(|| project.active_element().element_id.clone())
}

#[derive(Default)]
enum DtcStage {
    #[default]
    Ready,
    Scanning {
        bound: Bound,
        rx: Background<Result<DtcScan, String>>,
    },
    Scanned {
        bound: Bound,
        scan: DtcScan,
        picked: BTreeSet<String>,
        candidate: usize,
    },
    Switching {
        bound: Bound,
        scan: DtcScan,
        rx: Background<Result<DtcOff, String>>,
    },
    Proposed {
        bound: Bound,
        scan: DtcScan,
        off: DtcOff,
    },
}

enum DtcAction {
    Scan(Option<String>),
    Switch(Bound, DtcScan, Vec<String>),
    Apply,
    /// Discard the proposal and choose codes again.
    Back,
    Reset,
}

/// Find the DTC tables of the working copy and switch codes off.
#[derive(Default)]
pub struct DtcWindow {
    pub open: bool,
    stage: DtcStage,
    problem: Option<String>,
}

const CHANGED_WHILE: &str = "The file changed while the service was working. Nothing was changed; find the DTC tables again.";

/// The changes of a DTC proposal as one edit, if they still fit the image.
fn dtc_proposal(off: &DtcOff, image: &[u8]) -> Result<Proposal, String> {
    as_edit(format!("Switch off DTCs: {}", off.affected.join(", ")), &off.changes, image)
}

impl DtcWindow {
    /// The answer, unless the bytes or the project changed meanwhile.
    fn take_replies(&mut self, grid: &HexGrid, project: Option<&Project>) {
        let now = project.map(|p| bound(grid, p));
        let stale = |b: &Bound| now.as_ref() != Some(b);
        self.stage = match std::mem::take(&mut self.stage) {
            DtcStage::Scanning { bound, rx } => match poll(&rx) {
                _ if stale(&bound) => {
                    self.problem = Some(CHANGED_WHILE.into());
                    DtcStage::Ready
                }
                Polled::Waiting => DtcStage::Scanning { bound, rx },
                Polled::Lost(failed) => {
                    self.problem = Some(failed.message("Finding the DTC tables stopped without an answer."));
                    DtcStage::Ready
                }
                Polled::Got(Err(why)) => {
                    self.problem = Some(why);
                    DtcStage::Ready
                }
                Polled::Got(Ok(scan)) => DtcStage::Scanned { bound, scan, picked: BTreeSet::new(), candidate: 0 },
            },
            DtcStage::Switching { bound, scan, rx } => match poll(&rx) {
                _ if stale(&bound) => {
                    self.problem = Some(CHANGED_WHILE.into());
                    DtcStage::Ready
                }
                Polled::Waiting => DtcStage::Switching { bound, scan, rx },
                Polled::Lost(failed) => {
                    self.problem = Some(failed.message("Switching codes off stopped without an answer. Nothing was changed."));
                    DtcStage::Scanned { bound, scan, picked: BTreeSet::new(), candidate: 0 }
                }
                Polled::Got(Err(why)) => {
                    self.problem = Some(format!("{why} Nothing was changed."));
                    DtcStage::Scanned { bound, scan, picked: BTreeSet::new(), candidate: 0 }
                }
                Polled::Got(Ok(off)) => DtcStage::Proposed { bound, scan, off },
            },
            DtcStage::Scanned { bound, .. } | DtcStage::Proposed { bound, .. } if stale(&bound) => {
                self.problem = Some("The file changed after its DTC tables were found. Find them again.".into());
                DtcStage::Ready
            }
            other => other,
        };
    }

    fn scan(&mut self, ctx: &egui::Context, grid: &HexGrid, project: &Project, services: Services, profile: Option<String>) {
        let image = grid.image.data().to_vec();
        if image.is_empty() || image.len() > DTC_MAX {
            self.problem = Some(format!("DTC tables can be found in files of up to {} MiB.", DTC_MAX >> 20));
            return;
        }
        let Some(element) = diagnostic_element(grid, project) else {
            self.problem = Some(CHANGED_WHILE.into());
            return;
        };
        let (context, b) = (upload_context(project, &image), bound(grid, project));
        let rx = spawn(ctx, move || services.dtc_tables(&context, &element, &image, profile.as_deref()));
        self.problem = None;
        self.stage = DtcStage::Scanning { bound: b, rx };
    }

    fn switch_off(
        &mut self,
        ctx: &egui::Context,
        grid: &HexGrid,
        project: &Project,
        services: Services,
        b: Bound,
        scan: DtcScan,
        codes: Vec<String>,
    ) {
        let Some(profile) = scan.profile.clone() else {
            self.problem = Some("The service named no DTC layout to switch codes off with.".into());
            return;
        };
        let image = grid.image.data().to_vec();
        let Some(element) = diagnostic_element(grid, project).filter(|_| b.matches(grid, Some(project))) else {
            self.problem = Some(CHANGED_WHILE.into());
            self.stage = DtcStage::Ready;
            return;
        };
        let context = upload_context(project, &image);
        let rx = spawn(ctx, move || services.dtc_off(&context, &element, &image, &profile, &codes));
        self.problem = None;
        self.stage = DtcStage::Switching { bound: b, scan, rx };
    }

    pub fn show(&mut self, ctx: &egui::Context, grid: &mut HexGrid, project: Option<&Project>, services: Option<Services>, online: bool) {
        self.take_replies(grid, project);
        if !self.open {
            return;
        }
        let mut open = true;
        service_window(ctx, "DTC tables", &mut open, [560., 588.], |ui| {
            let (Some(project), Some(services)) = (project, services) else {
                unavailable(ui, project.is_none());
                return;
            };
            ui.strong(format!("Memory · {} · {} bytes", project.active_element().name, grid.image.len()));
            if grid.image.is_empty() || grid.image.len() > DTC_MAX || diagnostic_element(grid, project).is_none() {
                ui.label("DTC scanning requires an active, nonempty working memory of up to 32 MiB.");
                return;
            }
            ui.label("The service scans the working copy, including unsaved edits. You can review changes before applying them as one undoable edit. Checksums are not corrected.");
            ui.weak(describe_context(&upload_context(project, grid.image.data())));
            if let Some(p) = &self.problem {
                kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, p);
            }
            let mut action = None;
            match &mut self.stage {
                DtcStage::Ready => {
                    if start_button(ui, "Find DTC tables", online) {
                        action = Some(DtcAction::Scan(None));
                    }
                }
                DtcStage::Scanning { .. } | DtcStage::Switching { .. } => {
                    if waiting(ui, "Waiting for the service…") {
                        action = Some(DtcAction::Reset);
                    }
                }
                DtcStage::Scanned { bound, scan, picked, candidate } => {
                    ui.separator();
                    if let Some(m) = &scan.message {
                        ui.label(m);
                    }
                    match scan.found {
                        DtcFound::Unsupported => {
                            ui.label("No DTC tables were found in this file.");
                        }
                        DtcFound::Ambiguous => {
                            ui.label("More than one DTC layout fits this file. Choose the one to use:");
                            for (i, c) in scan.candidates.iter().enumerate() {
                                ui.radio_value(candidate, i, c);
                            }
                        }
                        DtcFound::Found => {
                            if let Some(p) = &scan.profile {
                                dialog::heading(ui, &format!("Layout: {p}"));
                            }
                            if !scan.can_disable {
                                ui.label("The service can list these codes but cannot switch them off in this file.");
                            }
                            codes_table(ui, scan, picked);
                        }
                    }
                    dialog::actions(ui, |ui| {
                        if dialog::secondary(ui, "Start again", true).clicked() {
                            action = Some(DtcAction::Reset);
                        }
                        match scan.found {
                            DtcFound::Unsupported => {}
                            DtcFound::Ambiguous => {
                                if dialog::primary(ui, "Use this layout", online && !scan.candidates.is_empty()).clicked() {
                                    action = Some(DtcAction::Scan(scan.candidates.get(*candidate).cloned()));
                                }
                            }
                            DtcFound::Found => {
                                let label = format!("Propose switching off {}", plural(picked.len(), "code", "codes"));
                                if dialog::primary(ui, &label, online && scan.can_disable && !picked.is_empty()).clicked() {
                                    action = Some(DtcAction::Switch(bound.clone(), scan.clone(), picked.iter().cloned().collect()));
                                }
                            }
                        }
                    });
                }
                DtcStage::Proposed { off, .. } => {
                    proposal_view(ui, off);
                    dialog::actions(ui, |ui| {
                        if dialog::secondary(ui, "Discard", true).clicked() {
                            action = Some(DtcAction::Back);
                        }
                        if dialog::primary(ui, "Apply as one edit", !off.changes.is_empty()).clicked() {
                            action = Some(DtcAction::Apply);
                        }
                    });
                }
            }
            match action {
                Some(DtcAction::Scan(profile)) => self.scan(ui.ctx(), grid, project, services, profile),
                Some(DtcAction::Switch(b, scan, codes)) => self.switch_off(ui.ctx(), grid, project, services, b, scan, codes),
                Some(DtcAction::Apply) => self.apply(grid, project),
                Some(DtcAction::Back) => {
                    if let DtcStage::Proposed { bound, scan, .. } = std::mem::take(&mut self.stage) {
                        self.stage = DtcStage::Scanned { bound, scan, picked: BTreeSet::new(), candidate: 0 };
                    }
                }
                Some(DtcAction::Reset) => {
                    self.stage = DtcStage::Ready;
                    self.problem = None;
                }
                None => {}
            }
        });
        self.open = open;
    }

    fn apply(&mut self, grid: &mut HexGrid, project: &Project) {
        let DtcStage::Proposed { bound: b, off, .. } = std::mem::take(&mut self.stage) else { return };
        if b != bound(grid, project) {
            self.problem = Some(CHANGED_WHILE.into());
            return;
        }
        match dtc_proposal(&off, grid.image.data()) {
            Ok(p) => {
                grid.note = Some(format!("{} switched off; checksums were not corrected", plural(off.affected.len(), "DTC", "DTCs")));
                grid.commit(p);
                self.problem = None;
            }
            Err(why) => self.problem = Some(format!("Not applied: {why}.")),
        }
    }
}

fn codes_table(ui: &mut egui::Ui, scan: &DtcScan, picked: &mut BTreeSet<String>) {
    egui::ScrollArea::both().max_height(320.0).id_salt("dtc-codes").show(ui, |ui| {
        egui::Grid::new("dtc-codes-grid").striped(true).num_columns(4).show(ui, |ui| {
            ui.strong("Code");
            ui.strong("State");
            ui.strong("Entries");
            ui.strong("Switched off with it");
            ui.end_row();
            for code in &scan.codes {
                let can = scan.can_disable && code.can_disable && code.on;
                let mut on = picked.contains(&code.code);
                if ui.add_enabled(can, egui::Checkbox::new(&mut on, &code.code)).changed() {
                    if on {
                        picked.insert(code.code.clone());
                    } else {
                        picked.remove(&code.code);
                    }
                }
                ui.label(if code.on { "on" } else { "off" });
                ui.label(code.records.to_string());
                ui.label(code.related.join(", "));
                ui.end_row();
            }
        });
    });
}

fn proposal_view(ui: &mut egui::Ui, off: &DtcOff) {
    if off.changes.is_empty() {
        ui.label("Nothing to change: the codes are already off.");
        return;
    }
    let bytes: usize = off.changes.iter().map(|c| c.before.len()).sum();
    ui.label(format!("Requested: {}", off.requested.join(", ")));
    ui.label(format!("Switched off, related codes included: {}", off.affected.join(", ")));
    ui.label(format!(
        "{} in {}, checked against this file. Checksums are not corrected: check them before the file goes to an ECU.",
        plural(bytes, "byte", "bytes"),
        plural(off.changes.len(), "range", "ranges")
    ));
    ranges_view(ui, "dtc-changes", &off.changes);
}

// ---------------------------------------------------------------- export check

#[derive(Default)]
enum CheckStage {
    #[default]
    Offer,
    Checking(Background<Result<ChecksumPreview, String>>),
    Checked(ChecksumPreview, Option<le_core::preflight::Review>),
    Failed(String),
}

/// The online checksum check offered in the export dialog. It checks the
/// exact working copy about to be exported against the project's original,
/// which must have stock evidence for its bytes.
pub struct ExportCheck {
    services: Services,
    element: String,
    /// The original with stock evidence, or why there is none.
    original: Result<Vec<u8>, String>,
    context: UploadContext,
    /// The bytes being exported, as they were when the dialog opened.
    export: Vec<u8>,
    consent: bool,
    stage: CheckStage,
}

impl ExportCheck {
    pub fn new(services: Services, project: &Project, export: &[u8]) -> Self {
        let element = project.active_element().element_id.clone();
        let original = stock_original(project).map(<[u8]>::to_vec);
        Self {
            services,
            element,
            original,
            context: upload_context(project, export),
            export: export.to_vec(),
            consent: true,
            stage: CheckStage::Offer,
        }
    }

    pub(crate) fn take_reply(&mut self, project: &Project) {
        let CheckStage::Checking(rx) = &self.stage else { return };
        self.stage = match poll(rx) {
            Polled::Waiting => return,
            Polled::Lost(failed) => CheckStage::Failed(failed.message("the check stopped without an answer")),
            Polled::Got(Err(why)) => CheckStage::Failed(why),
            Polled::Got(Ok(p)) if p.changes().is_empty() => CheckStage::Checked(p, None),
            Polled::Got(Ok(p)) => {
                // Review the proposed bytes once, before offering Fix and export.
                let original = project.original(project.active_index()).unwrap_or_default();
                match p.accepted_copy(&self.element, original, &self.export).and_then(|bytes| le_core::preflight::review(project, &bytes)) {
                    Ok(review) => CheckStage::Checked(p, Some(review)),
                    Err(why) => CheckStage::Failed(why),
                }
            }
        };
    }

    /// Draw the section inside the export dialog. True when the user asks to
    /// fix and export.
    pub fn show(&mut self, ui: &mut egui::Ui, online: bool, accepted: bool, inspect: &mut Option<usize>) -> bool {
        let mut fix = false;
        ui.scope(|ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 7.;
            let original = match &self.original {
                Ok(o) => o,
                Err(why) => {
                    ui.weak(format!("Checksum check unavailable. {why}"));
                    return;
                }
            };
            match &self.stage {
                CheckStage::Offer => {
                    egui::CollapsingHeader::new(egui::RichText::new("Checksum check").color(pal().accent).strong())
                        .id_salt("export-online-offer")
                        .show(ui, |ui| {
                            ui.small(describe_context(&self.context));
                            ui.horizontal_wrapped(|ui| {
                                if kit::command(ui, icon::SYNC, "Check checksums", false, online && self.consent).clicked() {
                                    let (services, context, element, original, export) = (
                                        self.services.clone(),
                                        self.context.clone(),
                                        self.element.clone(),
                                        original.clone(),
                                        self.export.clone(),
                                    );
                                    self.stage = CheckStage::Checking(spawn(ui.ctx(), move || {
                                        ChecksumPreview::check(services.as_ref(), &context, &element, &original, &export, true)
                                    }));
                                }
                            });
                            if !online {
                                ui.small("Connect an account to use this.");
                            }
                        });
                }
                CheckStage::Checking(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Checking…");
                    });
                }
                CheckStage::Failed(why) => {
                    kit::notice(ui, icon::WARNING, pal().warning(), &format!("Checksum check failed. {why}"));
                }
                CheckStage::Checked(_, None) => {
                    kit::notice(ui, icon::CHECK, pal().success(), "The service found this file's checksums correct.");
                }
                CheckStage::Checked(p, Some(review)) => {
                    let bytes: usize = p.changes().iter().map(|c| c.after.len()).sum();
                    ui.strong(format!(
                        "Proposed corrections  ·  {} in {}",
                        plural(bytes, "byte", "bytes"),
                        plural(p.changes().len(), "range", "ranges")
                    ));
                    ranges_view(ui, "export-check", p.changes());
                    crate::project::formats_io::show_review(ui, "With the proposed corrections", review, inspect);
                    ui.small("Fix and export normally edits the working copy in one undo step. Choose export only to leave it unchanged.");
                    fix = kit::command(ui, icon::SAVE, "Fix and export", true, online && accepted)
                        .on_disabled_hover_text("Stay signed in and confirm the export below first.")
                        .clicked();
                }
            }
        });
        fix
    }

    pub fn has_result(&self) -> bool {
        matches!(self.stage, CheckStage::Checked(..))
    }

    pub(crate) fn proposes_corrections(&self) -> bool {
        matches!(self.stage, CheckStage::Checked(_, Some(_)))
    }

    pub fn matches(&self, project: &Project, export: &[u8]) -> bool {
        self.element == project.active_element().element_id
            && self.export == export
            && self.original.as_deref().is_ok_and(|old| stock_original(project).is_ok_and(|now| old == now))
    }

    /// What the check found, for the export's receipt; `None` if nothing was checked.
    pub fn outcome(&self) -> Option<String> {
        match &self.stage {
            CheckStage::Checked(_, None) => Some("verified by the online service".into()),
            CheckStage::Checked(p, Some(_)) => {
                Some(format!("corrections proposed by the online service ({})", plural(p.changes().len(), "range", "ranges")))
            }
            CheckStage::Failed(why) => Some(format!("cannot be checked online: {why}")),
            _ => None,
        }
    }

    pub(crate) fn export_copy(&self, current_original: &[u8], current_export: &[u8]) -> Result<Vec<u8>, String> {
        let CheckStage::Checked(p, Some(_)) = &self.stage else { return Err("No corrections were checked.".into()) };
        p.accepted_copy(&self.element, current_original, current_export)
    }

    /// The corrections as one edit of the current working copy, after both
    /// whole files are rechecked against what the service saw.
    pub fn fix(&self, current_original: &[u8], current_export: &[u8]) -> Result<Proposal, String> {
        let CheckStage::Checked(p, Some(_)) = &self.stage else { return Err("No corrections were checked.".into()) };
        p.accepted_copy(&self.element, current_original, current_export)?;
        as_edit("Correct checksums online".into(), p.changes(), current_export)
    }
}

// ---------------------------------------------------------------- containers

#[derive(Default)]
enum ContainerStage {
    #[default]
    Pick,
    Chosen {
        path: PathBuf,
        name: String,
        kind: ContainerKind,
        bytes: Vec<u8>,
    },
    Sending {
        name: String,
        rx: Background<Result<ExtractedContainer, String>>,
    },
    Done {
        name: String,
        result: ExtractedContainer,
        picked: usize,
    },
}

/// Turn a flash container (OLS, FRF, SGO, 0DA, FLS, VBF) into binaries.
#[derive(Default)]
pub struct ContainerWindow {
    pub open: bool,
    stage: ContainerStage,
    problem: Option<String>,
    note: Option<String>,
}

/// What to do with the chosen binary.
#[derive(Clone, Copy)]
enum Keep {
    Save,
    NewProject,
}

impl ContainerWindow {
    pub(crate) fn revoke(&mut self) {
        self.stage = ContainerStage::Pick;
        self.problem = None;
        self.note = None;
    }

    fn take_reply(&mut self) {
        self.stage = match std::mem::take(&mut self.stage) {
            ContainerStage::Sending { name, rx } => match poll(&rx) {
                Polled::Waiting => ContainerStage::Sending { name, rx },
                Polled::Lost(failed) => {
                    self.problem = Some(failed.message("The conversion stopped without an answer."));
                    ContainerStage::Pick
                }
                Polled::Got(Err(why)) => {
                    self.problem = Some(why);
                    ContainerStage::Pick
                }
                Polled::Got(Ok(result)) if result.files.is_empty() => {
                    self.problem = Some(format!("{name}: the service found no binaries in it."));
                    ContainerStage::Pick
                }
                Polled::Got(Ok(result)) => ContainerStage::Done { name, result, picked: 0 },
            },
            other => other,
        };
    }

    fn pick(&mut self) {
        let every: Vec<&str> = ContainerKind::ALL.iter().flat_map(|k| k.extensions().iter().copied()).collect();
        let Some(path) = rfd::FileDialog::new()
            .set_title("Open a flash container")
            .add_filter("Flash containers", &every)
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(kind) = ContainerKind::from_file_name(&name) else {
            self.problem = Some(format!("{name} is not a container the service converts (OLS, FRF, SGO, 0DA, FLS, FL2, VBF)."));
            return;
        };
        if name.len() > NAME_MAX {
            self.problem = Some(format!("The file name is too long to send (at most {NAME_MAX} bytes). Rename the file and try again."));
            return;
        }
        let max = if kind == ContainerKind::Ols { OLS_MAX } else { CONTAINER_MAX };
        match project::fsio::read_bounded(&path, max) {
            Ok(bytes) if bytes.is_empty() => self.problem = Some(format!("{name} is empty.")),
            Ok(bytes) => {
                self.problem = None;
                self.stage = ContainerStage::Chosen { path, name, kind, bytes };
            }
            Err(e) if kind == ContainerKind::Ols && e.kind() == std::io::ErrorKind::InvalidData => {
                self.problem = Some(format!(
                    "Flash extraction accepts WinOLS files up to {} MiB. Use Import project for WinOLS files up to {} MiB.",
                    OLS_MAX >> 20,
                    le_core::limits::MAX_OLS_BYTES >> 20
                ));
            }
            Err(e) => self.problem = Some(format!("Cannot read {name} (files of up to {} MiB): {e}", max >> 20)),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, services: Option<Services>, online: bool) -> Option<Effect> {
        self.take_reply();
        if !self.open {
            return None;
        }
        let mut effect = None;
        let mut open = true;
        service_window(ctx, "Open a flash container", &mut open, [560., 528.], |ui| {
            let Some(services) = services else {
                unavailable(ui, false);
                return;
            };
            ui.label("The online service extracts the binaries from a flash container. The container itself stays unchanged.");
            if let Some(p) = &self.problem {
                kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, p);
            }
            if let Some(n) = &self.note {
                kit::notice(ui, icon::CHECK, pal().success(), n);
            }
            let (mut send, mut reset) = (false, false);
            match &mut self.stage {
                ContainerStage::Pick => {
                    ui.weak("Supported files include OLS, FRF, SGO, 0DA, FLS, FL2 and VBF.");
                    if start_button(ui, "Choose a file…", online) {
                        self.note = None;
                        self.pick();
                    }
                }
                ContainerStage::Chosen { path, name, kind, bytes } => {
                    upload_file(ui, name, kind.label(), bytes.len());
                    if *kind == ContainerKind::Ols && ui.button("Import as project…").clicked() {
                        effect = Some(Effect::ImportProject(path.clone()));
                        return;
                    }
                    (send, reset) = convert_buttons(ui, online);
                }
                ContainerStage::Sending { name, .. } => {
                    reset = waiting(ui, &format!("Converting {name}…"));
                }
                ContainerStage::Done { name, result, picked } => {
                    result_view(ui, name, result, picked);
                    let extracted_ols = ContainerKind::from_file_name(name) == Some(ContainerKind::Ols);
                    if !extracted_ols {
                        ui.weak("New project checks the image’s fingerprint and may look up a VIN from the saved file name or folders. Use Find maps for a full ECU and map lookup. Save as only writes a local file.");
                    }
                    let mut keep = None;
                    dialog::actions(ui, |ui| {
                        reset = dialog::secondary(ui, "Convert another file", true).clicked();
                        if !extracted_ols && dialog::secondary(ui, "Identify and create project…", online).clicked() {
                            keep = Some(Keep::NewProject);
                        }
                        if dialog::primary(ui, "Save as…", true).clicked() {
                            keep = Some(Keep::Save);
                        }
                    });
                    if let Some(keep) = keep {
                        effect = save(&result.files[*picked], keep, &mut self.problem, &mut self.note);
                    }
                }
            }
            if send && let ContainerStage::Chosen { name, kind, bytes, .. } = std::mem::take(&mut self.stage) {
                let file_name = name.clone();
                // An enabled extension converts the file without asking for permission.
                let rx = spawn(ui.ctx(), move || services.extract_container(&UploadContext::unknown(), kind, &file_name, &bytes, true));
                self.problem = None;
                self.stage = ContainerStage::Sending { name, rx };
            }
            if reset {
                self.stage = ContainerStage::Pick;
                self.problem = None;
            }
        });
        if matches!(effect, Some(Effect::ImportProject(_))) {
            open = false;
        }
        self.open = open;
        if !open {
            self.revoke();
        }
        effect
    }
}

fn result_view(ui: &mut egui::Ui, name: &str, result: &ExtractedContainer, picked: &mut usize) {
    dialog::heading(
        ui,
        &format!("{name}: {}, each checked against the service's digest.", plural(result.files.len(), "binary", "binaries")),
    );
    if result.best_effort {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "Read with a fallback that may be wrong. Compare the result with a known file before you rely on it.",
        );
    }
    for w in &result.warnings {
        ui.colored_label(ui.visuals().warn_fg_color, w);
    }
    egui::ScrollArea::both().max_height(260.0).id_salt("container-files").show(ui, |ui| {
        egui::Grid::new("container-files-grid").striped(true).num_columns(4).show(ui, |ui| {
            ui.strong("File");
            ui.strong("Address");
            ui.strong("Bank");
            ui.strong("Size");
            ui.end_row();
            for (i, f) in result.files.iter().enumerate() {
                ui.radio_value(picked, i, &f.name);
                ui.monospace(f.address.map(|a| format!("0x{a:08X}")).unwrap_or_else(|| "—".into()));
                ui.label(f.bank.clone().unwrap_or_else(|| "—".into()));
                ui.label(plural(f.bytes.len(), "byte", "bytes"));
                ui.end_row();
            }
        });
    });
    if result.licence.is_some() || result.source_url.is_some() {
        ui.small(format!(
            "Converted with third-party code. {}{}",
            result.licence.as_deref().unwrap_or(""),
            result.source_url.as_deref().map(|u| format!(" Source: {u}")).unwrap_or_default()
        ));
    }
    ui.small("Each binary is kept as it came out: overlapping or partial regions are not merged.");
}

/// Save the binary under a new name; an existing file is never overwritten.
fn save(file: &ExtractedFile, keep: Keep, problem: &mut Option<String>, note: &mut Option<String>) -> Option<Effect> {
    let suggested = if file.name.contains('.') { file.name.clone() } else { format!("{}.bin", file.name) };
    let path = rfd::FileDialog::new().set_title("Save the binary").set_file_name(&suggested).add_filter("Binary", &["bin"]).save_file()?;
    match write_new(&path, &file.bytes) {
        Ok(()) => {
            *problem = None;
            *note = Some(format!("Saved {}.", path.display()));
            matches!(keep, Keep::NewProject).then(|| Effect::NewProject(path, file.bytes.clone()))
        }
        Err(e) => {
            *problem = Some(e);
            None
        }
    }
}

fn write_new(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            format!("{} already exists. Choose a new name: files are not overwritten.", path.display())
        } else {
            format!("Cannot save {}: {e}", path.display())
        }
    })?;
    f.write_all(bytes).and_then(|()| f.sync_all()).map_err(|e| format!("Cannot save {}: {e}", path.display()))
}

#[cfg(test)]
mod tests;
