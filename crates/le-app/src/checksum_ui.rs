//! The Checksums window (SPEC3 §10): the project's checksum blocks with their
//! state, a form to define a block over the selection, and Verify and
//! Correct. Correct is one undo step through the hex view's history.
//!
//! The blocks live in the project's `checksums.json`. The status bar shows
//! [`ChecksumWindow::status_text`]; an export passes
//! [`ChecksumWindow::export_state`] to the "checksums not checked"
//! confirmation (CHK-5).
//!
//! The methods on offer are the built-in algorithms and every checksum routine
//! of a ready provider in the service registry (a plugin, a compiled-in
//! extension), each shown with its provider. A block whose provider cannot be
//! used now is "cannot be checked", with the provider's own reason: never
//! skipped, never counted as passing. Checking and correcting call the
//! routines of providers off the UI thread, so a slow plugin never freezes the
//! window; a correction is applied on the UI thread as one undo step, and only
//! if the file has not changed meanwhile.
//!
//! The [`calculator`] helps to find out which method a stored value comes from.
//! Blocks that the file itself lists in a table are read in [`table`]. The
//! blocks of one file are kept for the next file of the same ECU in [`profiles`].
//! [`recheck`] keeps the state true between checks: it sees an edit under a
//! block at once and checks again when the edits have stopped.

mod calculator;
mod evidence;
mod profiles;
mod recheck;
mod review;
mod selected;
mod table;
#[cfg(test)]
pub(crate) use evidence::declare_read_in_ui;
pub(crate) use recheck::Tone;
use review::{CoverMap, Stamp};
pub(crate) use review::{CoverageBasis, EditGuard, EditReview};
mod export;
pub(crate) use export::ExportChecks;

use std::path::PathBuf;

use eframe::egui;
use le_core::checksum::{
    self, Algorithm, Block, CRC_PRESETS, ChecksumsFile, Complement, Order, Original, OriginalEvidence, Refused, Registry, Report, Status,
    Storage, SumSpec, Summary,
};
use le_core::edit::Proposal;
use le_core::project::receipts::ChecksumMethodUse;
use le_core::project::{self, Project};
use le_core::provenance::ProviderRecord;
use le_ui::dialog;

use crate::app::background::Background;
use crate::grid::HexGrid;
use crate::services::providers::Providers;
use crate::{chrome::icon, kit, theme::pal};

/// The algorithms the form offers.
fn presets() -> Vec<(String, Algorithm)> {
    let sum = |word, bits, order| Algorithm::Sum(SumSpec::new(word, bits, Complement::None, order));
    let mut out = vec![
        ("8-bit sum of bytes".to_string(), sum(1, 8, Order::Big)),
        ("16-bit sum of bytes".to_string(), sum(1, 16, Order::Big)),
        ("32-bit sum of bytes".to_string(), sum(1, 32, Order::Big)),
        ("16-bit sum of 16-bit HiLo words".to_string(), sum(2, 16, Order::Big)),
        ("16-bit sum of 16-bit LoHi words".to_string(), sum(2, 16, Order::Little)),
        ("32-bit sum of 16-bit HiLo words".to_string(), sum(2, 32, Order::Big)),
        ("32-bit sum of 32-bit HiLo words".to_string(), sum(4, 32, Order::Big)),
        ("32-bit sum of 32-bit LoHi words".to_string(), sum(4, 32, Order::Little)),
        ("Multipoint block (Bosch-style, sum and complement)".to_string(), Algorithm::MULTIPOINT),
    ];
    out.extend(CRC_PRESETS.iter().map(|(name, spec, _)| (name.to_string(), Algorithm::Crc(*spec))));
    out
}

const COMPLEMENTS: [(Complement, &str); 3] =
    [(Complement::None, "as is"), (Complement::Ones, "inverted (ones' complement)"), (Complement::Twos, "negated (two's complement)")];

/// What the confirmation on export is told (CHK-5, CHK-6).
#[derive(Clone, Debug, PartialEq)]
pub struct ExportState {
    /// `None`: not checked since the last change, or no blocks.
    pub summary: Option<Summary>,
    pub reports: Vec<Report>,
    pub module_version: &'static str,
    /// The blocks a provider computes, with who and what the check said.
    pub methods: Vec<ChecksumMethodUse>,
}

/// The form for a new block.
#[derive(Clone, PartialEq)]
struct Form {
    editing: Option<Block>,
    /// A new block covers `ranges` instead of the selection (the calculator filled it in).
    typed: bool,
    ranges: String,
    name: String,
    preset: usize,
    /// A method of a provider (its id) instead of a built-in preset.
    method: Option<String>,
    complement: Complement,
    /// Storage offset, hex.
    storage: String,
    order: Order,
}

impl Form {
    /// The block covers the ranges typed in the form, not the selection.
    fn own_ranges(&self) -> bool {
        self.editing.is_some() || self.typed
    }
}

impl Default for Form {
    fn default() -> Self {
        Form {
            editing: None,
            typed: false,
            ranges: String::new(),
            name: String::new(),
            preset: 0,
            method: None,
            complement: Complement::None,
            storage: String::new(),
            order: Order::Big,
        }
    }
}

#[derive(Default)]
pub struct ChecksumWindow {
    pub open: bool,
    warn_uncovered: bool,
    /// Check again by itself when the edits have stopped. The owner sets it from the user's settings.
    pub(crate) auto_check: bool,
    recheck: recheck::Recheck,
    file: ChecksumsFile,
    pub(crate) blocks_saved: bool,
    /// The bound project folder. Write access is checked again on each change.
    root: Option<PathBuf>,
    element: String,
    /// Blocks without an explicit element id always belong to the primary element.
    first: String,
    reports: Vec<Report>,
    /// Image revision the reports are for.
    checked: Option<u64>,
    stamp: Option<Stamp>,
    /// What the blocks leave uncovered, for the warning before an edit.
    cover: Option<CoverMap>,
    /// The provider-backed blocks as they were when the reports were made.
    methods: Vec<ChecksumMethodUse>,
    form: Form,
    /// What the user started with, including any defaults kept after Add.
    clean_form: Form,
    reload_needed: bool,
    evidence: evidence::Form,
    /// Why the last action did not do what was asked.
    pub problem: Option<String>,
    /// A check or a correction that is running off the UI thread.
    job: Option<Job>,
    selected: Option<selected::Correction>,
    calculator: calculator::Calculator,
    table: table::TableBlocks,
    profiles: profiles::ProfileTools,
    /// Bring the form into view: a match was just taken into it.
    show_form: bool,
    /// How often the cover map was built, so a test can tell a kept one.
    #[cfg(test)]
    cover_builds: usize,
    /// How often the hex view's coverage asked for a registry.
    #[cfg(test)]
    coverage_registries: usize,
    /// How often the settings of a check or a guard were copied.
    #[cfg(test)]
    settings_builds: usize,
}

/// What a background check hands back.
struct Verified {
    reports: Vec<Report>,
    /// Set when a routine panicked.
    stopped: Option<String>,
}

/// What a background correction hands back: the writes, applied on the UI thread.
struct Corrected {
    proposal: Proposal,
    refused: Vec<Refused>,
    stopped: Option<String>,
}

enum Job {
    Selected(Background<Result<selected::Correction, String>>),
    /// Checking the file as it was at this revision.
    Verify {
        revision: u64,
        rx: Background<Verified>,
        uses: Vec<Use>,
    },
    /// Working out the writes for the file as it was at this revision.
    Correct {
        revision: u64,
        rx: Background<Corrected>,
    },
}

/// A provider can be reloaded under the same displayed IDs. Keep a weak
/// identity so a stale result cannot bind to a replacement implementation.
#[derive(Clone)]
struct Routine(std::sync::Weak<dyn checksum::ChecksumRoutine>);

impl PartialEq for Routine {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

/// A block that a provider computes, and who that is, noted when the work starts.
#[derive(Clone, PartialEq)]
struct Use {
    reason: Option<String>,
    block: String,
    block_id: String,
    method_id: String,
    info: Option<checksum::MethodInfo>,
    routine: Option<Routine>,
    provider: Option<ProviderRecord>,
}

fn is_routine(b: &Block) -> bool {
    matches!(b.algorithm, Algorithm::Routine { .. })
}

fn routine_ids(blocks: &[Block]) -> Vec<&str> {
    blocks.iter().filter_map(|b| if let Algorithm::Routine { id, .. } = &b.algorithm { Some(id.as_str()) } else { None }).collect()
}

/// What a background job works on: the file and everything the routines need,
/// copied, so nothing the UI holds is shared.
struct Snapshot {
    blocks: Vec<Block>,
    image: Vec<u8>,
    original: Option<Vec<u8>>,
    evidence: Option<OriginalEvidence>,
    registry: Registry,
}

impl Snapshot {
    fn original(&self) -> Original<'_> {
        Original { bytes: self.original.as_deref(), evidence: self.evidence.as_ref() }
    }
}

fn spawn<T: Send + 'static>(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Background<T> {
    Background::spawn(ctx, "lt-checksums", work)
}

const STOPPED: &str = "a checksum routine stopped after an internal error; nothing was changed";

impl ChecksumWindow {
    pub(crate) fn has_pending_changes(&self) -> bool {
        self.form != self.clean_form
    }

    fn set_clean_form(&mut self, form: Form) {
        self.clean_form = form.clone();
        self.form = form;
    }

    /// Take the blocks of a newly opened project (or none).
    pub fn load(&mut self, project: Option<&Project>) {
        self.evidence = Default::default();
        self.stamp = None;
        self.recheck.forget();
        self.selected = None;
        self.calculator.forget();
        self.table.forget();
        self.set_clean_form(Form::default());
        self.reports.clear();
        self.methods.clear();
        self.job = None;
        self.checked = None;
        self.problem = None;
        self.root = project.map(|p| p.root().to_path_buf());
        self.element = project.map(|p| p.active_element().element_id.clone()).unwrap_or_default();
        self.first = project.and_then(|p| p.manifest().elements.first()).map(|e| e.element_id.clone()).unwrap_or_default();
        self.reload_needed = false;
        self.file = match project.map(|p| project::checksums::load(p.root())) {
            Some(Ok(f)) => f,
            Some(Err(e)) => {
                self.reload_needed = true;
                self.problem = Some(format!("checksum blocks not read: {e}"));
                ChecksumsFile::new()
            }
            None => ChecksumsFile::new(),
        };
    }

    fn blocks(&self) -> Vec<Block> {
        self.file.blocks_in(&self.element, &self.first).cloned().collect()
    }

    /// A sibling owns the shared project at this point. Its active memory
    /// may differ from ours, and a definition refresh must not reset our draft.
    pub(crate) fn refresh_from_peer(&mut self, project: &Project, memory: usize) {
        let draft = std::mem::take(&mut self.form);
        let clean = std::mem::take(&mut self.clean_form);
        let element = std::mem::take(&mut self.element);
        let mut calculator = std::mem::take(&mut self.calculator);
        let mut table = std::mem::take(&mut self.table);
        let same_project = self.root.as_deref() == Some(project.root());
        self.load(Some(project));
        let mut same_memory = false;
        if let Some(own) = project.manifest().elements.get(memory) {
            self.element.clone_from(&own.element_id);
            same_memory = same_project && element == self.element;
            if same_memory {
                self.form = draft;
                self.clean_form = clean;
            }
        }
        // The calculator reads this window's bytes, which a sibling's saved block
        // did not change. Its results say so themselves when the bytes do change.
        if !same_memory {
            calculator.forget();
            table.forget();
        }
        self.calculator = calculator;
        self.table = table;
    }

    fn can_save(&self, project: Option<&Project>) -> bool {
        match project {
            Some(p) => p.is_writable() && self.root.as_deref() == Some(p.root()) && self.element == p.active_element().element_id,
            None => self.root.is_none(),
        }
    }

    fn conflict(&self) -> bool {
        self.form.editing.as_ref().is_some_and(|old| !self.file.blocks.contains(old))
    }

    fn save(&mut self, previous: ChecksumsFile, project: Option<&Project>) -> bool {
        if !self.can_save(project) {
            self.file = previous;
            self.problem = Some("Checksum settings were not saved. Check the project, memory and write access.".into());
            return false;
        }
        if let Some(root) = &self.root {
            let result = project::checksums::load(root).and_then(|current| {
                if current != previous {
                    return Err(std::io::Error::other("Settings changed on disk. Reopen before saving."));
                }
                project::checksums::save(root, &self.file)
            });
            match result {
                Ok(()) => self.blocks_saved = true,
                Err(e) => {
                    self.file = previous;
                    self.problem = Some(format!("Checksum blocks were not saved. {e}"));
                    return false;
                }
            }
        }
        true
    }

    fn settings_on_disk(&self, project: Option<&Project>) -> bool {
        project.is_none_or(|p| project::checksums::load(p.root()).is_ok_and(|current| current == self.file))
    }

    /// Verify both built-in and background reports against the saved definitions.
    fn accept_settings(&mut self, project: Option<&Project>) -> bool {
        if self.settings_on_disk(project) {
            return true;
        }
        self.checked = None;
        self.reports.clear();
        self.methods.clear();
        self.reload_needed = true;
        self.problem = Some("Checksum settings changed or could not be read. Reload settings and verify again.".into());
        false
    }

    /// The reports, if they are for the bytes on screen now.
    pub(crate) fn current(&self, grid: &HexGrid) -> Option<&[Report]> {
        (self.checked == Some(grid.image.revision()) && !self.reports.is_empty()).then_some(&self.reports[..])
    }

    /// A check or correction is running.
    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// For the status bar: "checksums unchecked", "checksums changed, not checked",
    /// "checksums OK", "checksums: 2 wrong", "no checksum blocks".
    pub fn status_text(&self, grid: &HexGrid) -> String {
        if self.job.is_some() {
            return "checking checksums…".into();
        }
        match self.current(grid).map(Summary::of) {
            None => self.unchecked_text().into(),
            Some(s) if s.all_ok() => "checksums OK".into(),
            Some(s) => format!("checksums: {}", s.label()),
        }
    }

    /// For the status bar's colour: whether the last check passed. `None`
    /// while unchecked or checking.
    pub fn status_ok(&self, grid: &HexGrid) -> Option<bool> {
        if self.job.is_some() {
            return None;
        }
        self.current(grid).map(|reports| Summary::of(reports).all_ok())
    }

    pub fn export_state(&self, grid: &HexGrid) -> ExportState {
        let reports = self.current(grid).map(<[Report]>::to_vec).unwrap_or_default();
        let methods = if reports.is_empty() { Vec::new() } else { self.methods.clone() };
        ExportState {
            summary: (!reports.is_empty()).then(|| Summary::of(&reports)),
            reports,
            module_version: checksum::MODULE_VERSION,
            methods,
        }
    }

    /// The blocks the last check could not check, each as "name: reason", for
    /// the export confirmation to name.
    pub fn cannot_check(&self, grid: &HexGrid) -> Vec<String> {
        self.current(grid)
            .map(|reports| {
                reports
                    .iter()
                    .filter(|r| {
                        matches!(
                            r.status,
                            Status::CannotCheck(_) | Status::Unsupported(_) | Status::Failed(_) | Status::MissingPrerequisite(_)
                        )
                    })
                    .map(|r| format!("{}: {}", r.name, r.status.label()))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn original<'a>(&'a self, project: Option<&'a Project>) -> Original<'a> {
        Original { bytes: project.and_then(|p| p.original(p.active_index())), evidence: self.file.evidence_in(&self.element, &self.first) }
    }

    /// The blocks a provider computes, with who that is now.
    fn uses(&self, blocks: &[Block], providers: Providers) -> Vec<Use> {
        blocks
            .iter()
            .filter_map(|b| {
                let Algorithm::Routine { id, .. } = &b.algorithm else { return None };
                let found = providers.registry.checksum_provider(id);
                Some(Use {
                    reason: providers.registry.checksum_unusable(id),
                    block: b.name.clone(),
                    block_id: b.id.clone(),
                    method_id: id.clone(),
                    info: found.as_ref().map(|(_, r)| r.info()),
                    routine: found.as_ref().map(|(_, r)| Routine(std::sync::Arc::downgrade(r))),
                    provider: found.map(|(i, _)| providers.record(&i)),
                })
            })
            .collect()
    }

    fn snapshot(&self, grid: &HexGrid, project: Option<&Project>, blocks: Vec<Block>, registry: Registry) -> Snapshot {
        let needs_original = blocks.iter().any(|b| {
            b.needs_original
                || matches!(&b.algorithm, Algorithm::Routine { id, .. } if registry.get(id).is_some_and(|r| r.info().needs_original))
        });
        let original = if needs_original { project.and_then(|p| p.original(p.active_index())).map(<[u8]>::to_vec) } else { None };
        Snapshot {
            blocks,
            image: grid.image.data().to_vec(),
            original,
            evidence: self.file.evidence_in(&self.element, &self.first).cloned(),
            registry,
        }
    }

    /// Check every block against the bytes now. Blocks that use a provider's
    /// routine are checked on another thread; the result arrives in [`show`](Self::show).
    pub fn verify(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>, providers: Providers) {
        if self.job.is_some() {
            return;
        }
        self.begin_check(grid, project, providers);
        let blocks = self.blocks();
        let registry = providers.registry.checksum_registry_for(routine_ids(&blocks));
        if !blocks.iter().any(is_routine) {
            self.reports = checksum::verify(&blocks, grid.image.data(), self.original(project), &registry);
            if !self.accept_settings(project) {
                return;
            }
            self.checked = Some(grid.image.revision());
            self.methods.clear();
            return;
        }
        let uses = self.uses(&blocks, providers);
        let revision = grid.image.revision();
        let s = self.snapshot(grid, project, blocks, registry);
        let rx = spawn(ctx, move || {
            match crate::services::extensions::inside(|| checksum::verify(&s.blocks, &s.image, s.original(), &s.registry)) {
                Ok(reports) => Verified { reports, stopped: None },
                Err(_) => Verified {
                    reports: s
                        .blocks
                        .iter()
                        .map(|b| Report { block_id: b.id.clone(), name: b.name.clone(), status: Status::Failed(STOPPED.into()) })
                        .collect(),
                    stopped: Some(STOPPED.into()),
                },
            }
        });
        self.job = Some(Job::Verify { revision, rx, uses });
    }

    /// Write the correct values as one undo step, then check again. With a
    /// provider's routine, the writes are worked out on another thread and
    /// applied by [`show`](Self::show) when they arrive.
    pub fn correct(&mut self, ctx: &egui::Context, grid: &mut HexGrid, project: Option<&Project>, providers: Providers) {
        if self.job.is_some() {
            return;
        }
        self.begin_check(grid, project, providers);
        let blocks = self.blocks();
        let registry = providers.registry.checksum_registry_for(routine_ids(&blocks));
        if blocks.iter().any(is_routine) {
            let revision = grid.image.revision();
            let mut s = self.snapshot(grid, project, blocks, registry);
            let rx = spawn(ctx, move || {
                let image = le_core::Image::new(std::mem::take(&mut s.image));
                match crate::services::extensions::inside(|| checksum::propose_correction(&s.blocks, &image, s.original(), &s.registry)) {
                    Ok((proposal, refused)) => Corrected { proposal, refused, stopped: None },
                    Err(_) => Corrected {
                        proposal: Proposal { label: String::new(), patches: Vec::new(), cells: 0, clamped: 0, merge_key: None },
                        refused: Vec::new(),
                        stopped: Some(STOPPED.into()),
                    },
                }
            });
            self.job = Some(Job::Correct { revision, rx });
            self.problem = None;
            return;
        }
        let (proposal, refused) = checksum::propose_correction(&blocks, &grid.image, self.original(project), &registry);
        self.apply_correction(ctx, grid, project, providers, proposal, refused);
    }

    /// The writes of a correction, through the hex view's history as one step, then a new check.
    fn apply_correction(
        &mut self,
        ctx: &egui::Context,
        grid: &mut HexGrid,
        project: Option<&Project>,
        providers: Providers,
        proposal: Proposal,
        refused: Vec<Refused>,
    ) {
        if grid.coverage_review.is_some() {
            self.problem = Some("An edit is awaiting coverage review. Try the correction again after resolving it.".into());
            return;
        }
        if !self.settings_on_disk(project) {
            self.problem = Some("Checksum settings changed or could not be read. No correction was written.".into());
            self.checked = None;
            return;
        }
        self.problem = (!refused.is_empty())
            .then(|| format!("not corrected: {}", refused.iter().map(|r| r.to_string()).collect::<Vec<_>>().join("; ")));
        if !refused.is_empty() {
            grid.note = Some("Checksum correction refused. No bytes changed.".into());
        } else if proposal.is_empty() {
            grid.note = Some("checksums: nothing to correct".into());
        } else {
            grid.note = Some(proposal.summary());
            grid.commit(proposal);
            if let Some(review) = &mut grid.coverage_review {
                review.reverify = true;
                return;
            }
        }
        self.verify(ctx, grid, project, providers);
    }

    /// Take the answer of a background job if it has arrived.
    fn poll(&mut self, ctx: &egui::Context, grid: &mut HexGrid, project: Option<&Project>, providers: Providers) {
        let Some(job) = self.job.take() else { return };
        match job {
            Job::Selected(rx) => match rx.answer(STOPPED) {
                None => self.job = Some(Job::Selected(rx)),
                Some(Err(why)) => self.problem = Some(why),
                Some(Ok(review)) => self.selected = Some(review),
            },
            Job::Verify { revision, rx, uses } => match rx.poll() {
                None => self.job = Some(Job::Verify { revision, rx, uses }),
                Some(Err(failed)) => self.problem = Some(failed.message("The check stopped without an answer.")),
                Some(Ok(done)) => {
                    if !self.accept_settings(project) {
                        return;
                    }
                    if grid.image.revision() != revision {
                        self.problem = Some("The file or checksum settings changed while it was being checked. Check again.".into());
                    } else {
                        self.methods = uses
                            .iter()
                            .map(|u| ChecksumMethodUse {
                                block: u.block.clone(),
                                method_id: u.method_id.clone(),
                                method_version: u.info.as_ref().map(|info| info.version.clone()).unwrap_or_default(),
                                state: done
                                    .reports
                                    .iter()
                                    .find(|r| r.block_id == u.block_id)
                                    .map_or_else(|| "not checked".to_string(), |r| r.status.label()),
                                provider: u.provider.clone(),
                            })
                            .collect();
                        self.reports = done.reports;
                        self.checked = Some(revision);
                        if done.stopped.is_some() {
                            self.problem = done.stopped;
                        }
                    }
                }
            },
            Job::Correct { revision, rx } => match rx.poll() {
                None => self.job = Some(Job::Correct { revision, rx }),
                Some(Err(failed)) => self.problem = Some(failed.message("The correction stopped without an answer. Nothing was written.")),
                Some(Ok(done)) if done.stopped.is_some() => self.problem = done.stopped,
                Some(Ok(done)) => {
                    if grid.image.revision() != revision {
                        self.problem = Some(
                            "The file changed while the corrections were being worked out, so nothing was written. Correct again.".into(),
                        );
                    } else {
                        self.apply_correction(ctx, grid, project, providers, done.proposal, done.refused);
                    }
                }
            },
        }
    }

    /// Add a block over the selection from the form.
    fn add_block(&mut self, grid: &HexGrid, providers: Providers, project: Option<&Project>) {
        let routine = match &self.form.method {
            Some(id) => match providers.registry.checksum_provider(id) {
                Some((_, r)) => Some(r.info()),
                None => {
                    self.problem = Some("that checksum method is not available now".into());
                    return;
                }
            },
            None => None,
        };
        let Some((name, mut algorithm)) = presets().into_iter().nth(self.form.preset) else { return };
        if let Some(m) = &routine {
            algorithm = Algorithm::Routine { id: m.id.clone(), params: serde_json::Value::Null };
        }
        let name = routine.as_ref().map_or(name, |m| m.name.clone());
        let multipoint = routine.is_none() && self.form.preset == MULTIPOINT_INDEX;
        if let (Algorithm::Sum(s), None) = (&mut algorithm, &routine)
            && !multipoint
        {
            s.complement = self.form.complement;
        }
        let Ok(offset) = usize::from_str_radix(self.form.storage.trim().trim_end_matches(['h', 'H']), 16) else {
            self.problem = Some("the storage offset is a hex number".into());
            return;
        };
        let ranges: Vec<_> = if self.form.own_ranges() {
            match selected::parse_ranges(&self.form.ranges, grid.image.len()) {
                Ok(ranges) => ranges,
                Err(reason) => {
                    self.problem = Some(reason);
                    return;
                }
            }
        } else if grid.has_selection() {
            grid.full_selection().ranges(&grid.layout())
        } else {
            self.problem = Some("select the bytes the checksum covers first".into());
            return;
        };
        let width = match &routine {
            Some(m) => m.storage_bytes,
            None => algorithm.value_bytes().unwrap_or(1) * if multipoint { 2 } else { 1 },
        };
        if offset.checked_add(width).is_none_or(|end| end > grid.image.len()) {
            self.problem = Some("the storage runs past the end of the file".into());
            return;
        }
        let storage = Storage { offset: offset as u64, order: self.form.order, with_complement: multipoint };
        let label = if self.form.name.trim().is_empty() { name } else { self.form.name.trim().to_string() };
        let mut block = Block::new(label, algorithm, ranges, storage);
        block.needs_original = routine.as_ref().is_some_and(|m| m.needs_original);
        block.element_id = self.element.clone();
        self.job = None;
        let previous = self.file.clone();
        if let Some(old) = &self.form.editing {
            let Some(index) = self.file.blocks.iter().position(|b| b == old) else {
                self.problem = Some("The block changed. Open it again before saving.".into());
                return;
            };
            block.id.clone_from(&old.id);
            block.element_id.clone_from(&old.element_id);
            if matches!((&block.algorithm, &old.algorithm),
                (Algorithm::Routine { id: a, .. }, Algorithm::Routine { id: b, .. }) if a == b)
            {
                block.algorithm.clone_from(&old.algorithm);
            }
            if block.algorithm == old.algorithm {
                block.needs_original = old.needs_original;
                block.storage.with_complement = old.storage.with_complement;
            }
            self.file.blocks[index] = block;
        } else {
            self.file.blocks.push(block);
        }
        if self.save(previous, project) {
            self.problem = None;
            self.checked = None;
            if self.form.editing.is_some() {
                self.set_clean_form(Form::default());
            } else {
                self.form.name.clear();
                // The next block is over the selection again.
                self.form.typed = false;
                self.form.ranges.clear();
                self.clean_form.clone_from(&self.form);
            }
        }
    }

    fn remove(&mut self, id: &str, project: Option<&Project>) {
        let previous = self.file.clone();
        self.file.blocks.retain(|b| b.id != id);
        if self.save(previous, project) {
            self.job = None;
            self.checked = None;
            self.reports.retain(|r| r.block_id != id);
        }
    }

    /// Keep the advisory visible in the grid even with the checksums dialog closed.
    fn pre_edit_warning(&mut self, grid: &HexGrid, providers: Providers) -> Option<String> {
        if !self.warn_uncovered {
            return None;
        }
        let coverage = self.cover_map(grid.image.len(), providers)?;
        let selection = grid.selected_ranges();
        let (what, at) = if selection.is_empty() {
            let (lo, hi) = grid.selection();
            ("Cursor", coverage.first_uncovered(lo..hi.saturating_add(1))?)
        } else {
            ("Selection", selection.iter().find_map(|r| coverage.first_uncovered(r.clone()))?)
        };
        let detail = if coverage.uncertain() { " · incomplete block information" } else { "" };
        Some(format!("{what} outside checksum coverage at 0x{at:X}{detail}"))
    }

    /// Draw the window. Edits go through `grid`'s undo history.
    pub fn show(&mut self, ctx: &egui::Context, grid: &mut HexGrid, project: Option<&Project>, providers: Providers) {
        if project.is_some_and(|p| self.element != p.active_element().element_id) {
            self.load(project);
        }
        self.refresh(grid, project, providers);
        self.poll(ctx, grid, project, providers);
        self.recheck_when_quiet(ctx, grid, project, providers);
        self.review_edits(ctx, grid, project, providers);
        self.review_selected(ctx, grid, project, providers);
        if let Some(warning) = self.pre_edit_warning(grid, providers) {
            egui::Area::new(egui::Id::unique("checksum-advisory"))
                .anchor(egui::Align2::CENTER_TOP, egui::vec2(0., crate::app::placing::tool_top(ctx)))
                .interactable(false)
                .show(ctx, |ui| {
                    egui::Frame::new().inner_margin(6).corner_radius(6).fill(pal().surface).show(ui, |ui| {
                        ui.colored_label(pal().warning(), warning);
                    });
                });
        }
        if !self.open {
            // The calculator belongs to this window, and must not come back unasked with it.
            self.calculator.close();
            self.table.close();
            self.profiles.close();
            return;
        }
        let mut open = self.open;
        let mut action = None;
        let writable = self.can_save(project);
        dialog::window(ctx, "Checksums").open(&mut open).resizable(true).default_size([640., 600.]).show(ctx, |ui| {
            let height = (ui.available_height() - ui.spacing().interact_size.y - 36.).max(50.);
            egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                if let Some(project) = project {
                    self.stock_evidence(ui, project);
                }
                if self.reload_needed
                    && let Some(p) = project
                    && ui.button("Reload settings").clicked()
                {
                    self.refresh_from_peer(p, grid.element_index);
                }
                action = self.contents(ui, grid, providers, writable);
            });
            // Keep the action in reach when the fields stack or the results grow.
            let ranges = grid.selected_ranges();
            let editing = self.form.editing.is_some();
            let missing = self.form.method.as_ref().is_some_and(|id| providers.registry.checksum_provider(id).is_none());
            let what = if editing {
                "Save block".into()
            } else if self.form.typed {
                match self.form.ranges.split(',').count() {
                    1 => format!("Add block over {}", self.form.ranges.trim().replace('-', "–")),
                    n => format!("Add block over {n} ranges"),
                }
            } else if grid.has_selection() {
                match ranges.as_ref() {
                    [range] => format!("Add block over {:X}–{:X}", range.start, range.end - 1),
                    _ => format!("Add block over {} ranges", ranges.len()),
                }
            } else {
                "Add block".into()
            };
            dialog::actions(ui, |ui| {
                if (editing || self.has_pending_changes()) && dialog::secondary(ui, "Cancel changes", true).clicked() {
                    if editing {
                        self.set_clean_form(Form::default());
                    } else {
                        self.form.clone_from(&self.clean_form);
                    }
                }
                let reason = if !writable {
                    "Read-only project"
                } else if missing {
                    "Choose an available checksum method first."
                } else if self.conflict() {
                    "Reload the changed block or cancel your changes first."
                } else {
                    "Select the bytes to cover first."
                };
                let mut add = dialog::primary(
                    ui,
                    &what,
                    writable && !missing && !self.conflict() && (self.form.own_ranges() || grid.has_selection()),
                );
                if !self.form.own_ranges() && ranges.len() > 1 {
                    add = add.on_hover_ui(|ui| {
                        let bytes = ranges.iter().map(|r| r.len()).sum::<usize>();
                        ui.label(format!("{bytes} bytes in {} ranges", ranges.len()));
                        for r in ranges.iter().take(12) {
                            ui.monospace(format!("{:X}–{:X}", r.start, r.end - 1));
                        }
                        if ranges.len() > 12 {
                            ui.weak(format!("{} more ranges", ranges.len() - 12));
                        }
                    });
                }
                if add.on_disabled_hover_text(reason).clicked() {
                    action = Some(Action::Add);
                }
            });
        });
        self.open = open;
        match action {
            Some(Action::Verify) => self.verify(ctx, grid, project, providers),
            Some(Action::Correct) => self.correct(ctx, grid, project, providers),
            Some(Action::Add) => self.add_block(grid, providers, project),
            Some(Action::Remove(id)) => self.remove(&id, project),
            Some(Action::Edit(id)) => self.edit_block(&id),
            Some(Action::Review(id)) => self.preview_selected(ctx, grid, project, providers, id),
            Some(Action::FromSelection) => self.fill_from_selection(grid),
            Some(Action::Calculator) => self.calculator.start(ctx, grid, project),
            Some(Action::Table) => {
                self.problem = None;
                self.table.open();
            }
            Some(Action::UndoTable) => self.undo_table_blocks(project),
            Some(Action::ShowCoverage(on)) => grid.shading.checksum_coverage = on,
            None => {}
        }
        self.show_calculator(ctx, grid, project);
        self.show_table(ctx, grid, project);
        self.show_profiles(ctx, grid, project, providers);
        self.refresh(grid, project, providers);
    }

    /// Put the storage just after the selection.
    fn fill_from_selection(&mut self, grid: &HexGrid) {
        if grid.has_selection() {
            let (_, hi) = grid.selection();
            self.form.storage = format!("{:X}", hi + 1);
        }
    }

    /// How a block's algorithm reads in the list, and why a block cannot be checked.
    fn algorithm_text(b: &Block, providers: Providers) -> (String, Option<String>) {
        let Algorithm::Routine { id, .. } = &b.algorithm else { return (b.algorithm.label(), None) };
        let shown = match providers.registry.checksum_provider(id) {
            Some((info, r)) => providers.described(&r.info().name, &info),
            None => format!("method {id}"),
        };
        (shown, providers.registry.checksum_unusable(id))
    }

    fn contents(&mut self, ui: &mut egui::Ui, grid: &HexGrid, providers: Providers, writable: bool) -> Option<Action> {
        let mut action = None;
        let blocks = self.blocks();
        let current = self.current(grid).is_some();
        let busy = self.job.is_some();
        let amber = pal().warning();
        ui.spacing_mut().item_spacing.y = 7.;
        if !writable {
            kit::notice(ui, icon::INFO, pal().ink, "Read-only project. You can verify the saved blocks here.");
        }
        ui.horizontal_wrapped(|ui| {
            if dialog::primary(ui, "Verify", !blocks.is_empty() && !busy).on_hover_text("Check every block against the bytes now").clicked()
            {
                action = Some(Action::Verify);
            }
            if dialog::secondary(ui, "Correct", writable && !blocks.is_empty() && !busy)
                .on_hover_text("Write the right values into the file, as one step you can undo")
                .clicked()
            {
                action = Some(Action::Correct);
            }
            if dialog::secondary(ui, "Calculator…", true)
                .on_hover_text("Work out every built-in sum and CRC over a range and find where the results are stored")
                .clicked()
            {
                action = Some(Action::Calculator);
            }
            if dialog::secondary(ui, "Blocks from a table…", writable)
                .on_hover_text("Add the blocks that a multipoint table in the file lists, from the table's address")
                .on_disabled_hover_text("Read-only project")
                .clicked()
            {
                action = Some(Action::Table);
            }
            self.profiles.buttons(ui, &self.file, writable, !blocks.is_empty());
            if let Some(n) = self.table.can_undo(&self.file)
                && dialog::secondary(ui, &table::TableBlocks::undo_label(n), writable)
                    .on_hover_text("Take out the blocks just added from the table, all at once")
                    .clicked()
            {
                action = Some(Action::UndoTable);
            }
            if busy {
                ui.spinner();
            }
            let colour = match self.current(grid).map(Summary::of) {
                Some(s) if !busy && s.all_ok() => pal().success(),
                Some(_) if !busy => amber,
                _ => pal().muted,
            };
            ui.colored_label(colour, self.status_text(grid));
            if !busy && let Some(reports) = self.current(grid) {
                ui.weak(format!("{} of {} blocks checked", reports.len(), blocks.len()));
            }
        });
        if blocks.is_empty() {
            kit::notice(
                ui,
                icon::INFO,
                pal().ink,
                if writable {
                    "No checksum blocks. Select the bytes a checksum covers, then add a block below."
                } else {
                    "No saved checksum blocks for this memory."
                },
            );
        } else {
            ui.checkbox(&mut self.warn_uncovered, "Warn before editing outside checksum coverage").on_hover_text(
                "Check changed bytes before applying each edit, including maps and pastes. Known checksum storage is excluded.",
            );
            self.recheck_switch(ui);
            let mut shown = grid.shading.checksum_coverage;
            if ui.checkbox(&mut shown, crate::dataview_ui::COVERAGE).on_hover_text(crate::dataview_ui::COVERAGE_TIP).changed() {
                action = Some(Action::ShowCoverage(shown));
            }
            kit::section(ui, "", |ui| {
                self.block_table(ui, &blocks, current, providers, writable, &mut action);
            });
        }
        if let Some(problem) = &self.problem {
            kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, problem);
        }
        ui.add_space(3.);
        if !writable {
            return action;
        }
        if self.conflict()
            && let Some(old) = &self.form.editing
        {
            if let Some(current) = blocks.iter().find(|b| b.id == old.id) {
                kit::notice(
                    ui,
                    icon::WARNING,
                    amber,
                    &format!("“{}” changed in another window. Reload discards your draft.", current.name),
                );
                if ui.button("Reload block").clicked() {
                    action = Some(Action::Edit(current.id.clone()));
                }
            } else {
                kit::notice(ui, icon::WARNING, amber, "This block was removed. Copy any details you need before cancelling changes.");
            }
        }
        let title = if self.form.editing.is_some() {
            "Edit checksum block"
        } else if self.form.typed {
            "New block from the calculator"
        } else {
            "New block over the selection"
        };
        let title = dialog::heading(ui, title);
        if std::mem::take(&mut self.show_form) {
            title.scroll_to_me(Some(egui::Align::TOP));
        }
        if self.form.own_ranges() {
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("Covered ranges (hex, inclusive)");
                ui.text_edit_singleline(&mut self.form.ranges).labelled_by(label.id);
                if ui.add_enabled(grid.has_selection(), egui::Button::new("Use selection")).clicked() {
                    self.form.ranges = ranges_text(&grid.selected_ranges());
                }
            });
        }
        self.block_form(ui, providers, &mut action);
        action
    }

    fn block_table(
        &self,
        ui: &mut egui::Ui,
        blocks: &[Block],
        current: bool,
        providers: Providers,
        writable: bool,
        action: &mut Option<Action>,
    ) {
        let amber = pal().warning();
        let mut blocked: Vec<String> = Vec::new();
        // Below the width of five readable columns keep the status and Remove
        // next to each block instead of hiding them off the right edge.
        let compact = ui.available_width() < 500. * (egui::TextStyle::Body.resolve(ui.style()).size / crate::theme::BODY_SIZE).max(1.);
        let mut rows = |ui: &mut egui::Ui| {
            for (i, b) in blocks.iter().enumerate() {
                let (algorithm, unusable) = Self::algorithm_text(b, providers);
                let covers = b.ranges.iter().map(|s| format!("{:X}–{:X}", s.start, s.end.saturating_sub(1))).collect::<Vec<_>>().join(", ");
                let storage = format!(
                    "{:X} {}{}",
                    b.storage.offset,
                    b.storage.order.label(),
                    if b.storage.with_complement { " +complement" } else { "" }
                );
                if compact {
                    if i > 0 {
                        ui.separator();
                    }
                    dialog::heading(ui, &b.name);
                    if b.name != algorithm {
                        ui.weak(algorithm);
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Covers");
                        ui.monospace(covers);
                        ui.label("Stored at");
                        ui.monospace(storage);
                    });
                } else {
                    ui.label(&b.name);
                    ui.label(algorithm);
                    ui.monospace(covers);
                    ui.monospace(storage);
                }
                ui.horizontal_wrapped(|ui| {
                    let report = self.reports.iter().find(|r| r.block_id == b.id).filter(|_| current);
                    if let Some(why) = &unusable {
                        // Its provider cannot be used now: say so, whatever an earlier check found.
                        ui.colored_label(amber, "cannot be checked").on_hover_text(why);
                        blocked.push(format!("{}: cannot be checked: {why}", b.name));
                    } else {
                        match report.map(|r| &r.status) {
                            None => ui.label("unchecked"),
                            Some(Status::Verified) => ui.colored_label(crate::theme::pal().success(), "OK"),
                            Some(s @ Status::Invalid { stored, expected }) => ui
                                .colored_label(ui.visuals().error_fg_color, s.label())
                                .on_hover_text(format!("stored {}, should be {}", hex(stored), hex(expected))),
                            Some(s) => ui.colored_label(amber, s.label()).on_hover_text(s.label()),
                        };
                    }
                    if ui
                        .add_enabled(writable && !self.has_pending_changes(), egui::Button::new("Edit").small())
                        .on_disabled_hover_text(if writable { "Save or cancel the current changes first." } else { "Read-only project" })
                        .clicked()
                    {
                        *action = Some(Action::Edit(b.id.clone()));
                    }
                    if ui
                        .add_enabled(writable && self.job.is_none() && unusable.is_none(), egui::Button::new("Review fix").small())
                        .clicked()
                    {
                        *action = Some(Action::Review(b.id.clone()));
                    }
                    if ui
                        .add_enabled(writable, egui::Button::new("Remove").small())
                        .on_hover_text(format!("Remove the block \"{}\"", b.name))
                        .clicked()
                    {
                        *action = Some(Action::Remove(b.id.clone()));
                    }
                });
                if !compact {
                    ui.end_row();
                }
            }
        };
        egui::ScrollArea::new([!compact, true]).id_salt("checksum-results").max_height(196.).auto_shrink([false, true]).show(ui, |ui| {
            if compact {
                rows(ui);
            } else {
                egui::Grid::new("checksum blocks").num_columns(5).striped(true).spacing([12., 4.]).show(ui, |ui| {
                    for h in ["Block", "Algorithm", "Covers", "Stored at", "State"] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    rows(ui);
                });
            }
        });
        for line in blocked {
            ui.colored_label(amber, line);
        }
    }

    fn block_form(&mut self, ui: &mut egui::Ui, providers: Providers, action: &mut Option<Action>) {
        let presets = presets();
        let ready = providers.registry.ready_checksums();
        let by_method = self
            .form
            .method
            .as_deref()
            .and_then(|id| providers.registry.checksum_provider(id))
            .map(|(i, r)| providers.described(&r.info().name, &i));
        let stacked = ui.available_width() < 390. * (egui::TextStyle::Body.resolve(ui.style()).size / crate::theme::BODY_SIZE).max(1.);
        let label = |ui: &mut egui::Ui, text: &str| {
            let response = ui.label(text);
            if stacked {
                ui.end_row();
            }
            response
        };
        egui::Grid::new(("checksum form", stacked)).num_columns(if stacked { 1 } else { 2 }).spacing([14., 7.]).show(ui, |ui| {
            let l = label(ui, "Name");
            let width = ui.available_width().clamp(110., 260.);
            ui.add(egui::TextEdit::singleline(&mut self.form.name).hint_text("optional").desired_width(width)).labelled_by(l.id);
            ui.end_row();
            label(ui, "Algorithm");
            let shown = match (&self.form.method, by_method) {
                (Some(id), None) => format!("Unavailable · {id}"),
                (_, Some(name)) => name,
                _ => presets[self.form.preset].0.clone(),
            };
            combo(ui, "Checksum algorithm", &shown, |ui| {
                // First, where they are seen: the built-in list is longer than the popup.
                let provided = !ready.ready.is_empty() || !ready.skipped.is_empty();
                if provided {
                    ui.weak("From plugins and extensions");
                }
                for (info, routine) in &ready.ready {
                    let m = routine.info();
                    if ui.selectable_label(self.form.method.as_deref() == Some(m.id.as_str()), providers.described(&m.name, info)).clicked()
                    {
                        self.form.method = Some(m.id);
                    }
                }
                for s in &ready.skipped {
                    let name = providers
                        .registry
                        .checksums()
                        .iter()
                        .find(|(i, _)| i.id == s.provider.id)
                        .map_or_else(|| s.provider.name.clone(), |(_, r)| r.info().name);
                    ui.add_enabled(false, egui::Button::new(format!("{} ({})", providers.described(&name, &s.provider), s.state.label())))
                        .on_disabled_hover_text(s.message());
                }
                if provided {
                    ui.separator();
                    ui.weak("Built in");
                }
                for (i, (name, _)) in presets.iter().enumerate() {
                    if ui.selectable_value(&mut self.form.preset, i, name).clicked() {
                        self.form.method = None;
                    }
                }
            });
            ui.end_row();
            let built_in_sum = self.form.method.is_none()
                && matches!(presets[self.form.preset].1, Algorithm::Sum(_))
                && self.form.preset != MULTIPOINT_INDEX;
            if built_in_sum {
                label(ui, "Stored");
                let shown = COMPLEMENTS.iter().find(|(c, _)| *c == self.form.complement).map_or("", |(_, t)| t);
                combo(ui, "Stored as", shown, |ui| {
                    for (c, text) in COMPLEMENTS {
                        ui.selectable_value(&mut self.form.complement, c, text);
                    }
                });
                ui.end_row();
            }
            let l = label(ui, "Stored at (hex)");
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.form.storage).desired_width(100.0).font(egui::TextStyle::Monospace))
                    .labelled_by(l.id);
                if ui.small_button("After selection").on_hover_text("Put the checksum just after the selected bytes").clicked() {
                    *action = Some(Action::FromSelection);
                }
            });
            ui.end_row();
            if self.form.method.is_none() {
                label(ui, "Byte order");
                combo(ui, "Storage byte order", self.form.order.label(), |ui| {
                    ui.selectable_value(&mut self.form.order, Order::Big, "HiLo");
                    ui.selectable_value(&mut self.form.order, Order::Little, "LoHi");
                });
                ui.end_row();
            }
        });
    }
}

/// Index of the multipoint preset in [`presets`].
const MULTIPOINT_INDEX: usize = 8;

enum Action {
    Verify,
    Correct,
    Add,
    Remove(String),
    Edit(String),
    Review(String),
    FromSelection,
    Calculator,
    /// Open the form that reads blocks from a table.
    Table,
    UndoTable,
    /// Draw what the blocks cover in the hex view, or not.
    ShowCoverage(bool),
}

/// Ranges as the form reads them: hex, inclusive.
fn ranges_text(ranges: &[std::ops::Range<usize>]) -> String {
    ranges.iter().map(|r| format!("{:X}-{:X}", r.start, r.end - 1)).collect::<Vec<_>>().join(", ")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// A combo box named for screen readers and tests.
fn combo(ui: &mut egui::Ui, name: &str, shown: &str, add: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width().clamp(110., 260.);
    let r = egui::ComboBox::from_id_salt(name).selected_text(shown).width(width).truncate().height(600.0).show_ui(ui, add);
    r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, name));
    r.response.on_hover_text(shown);
}

#[cfg(test)]
mod tests;
