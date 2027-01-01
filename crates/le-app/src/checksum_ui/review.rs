//! Checksum evidence is scoped to the provider, settings and image reviewed.
use std::sync::Arc;

use super::*;
use crate::app::document::DocumentStamp;
use le_core::preflight::Coverage;

#[derive(Clone, PartialEq)]
pub(super) struct Settings {
    file: ChecksumsFile,
    element: String,
    original_hash: Option<String>,
    methods: Vec<Use>,
}

impl Settings {
    /// Whether nothing they were made from has changed. Compares in place, as this runs every frame.
    pub(super) fn is_current(&self, window: &ChecksumWindow, project: Option<&Project>, providers: Providers) -> bool {
        self.element == window.element
            && self.file == window.file
            && self.original_hash.as_deref() == original_hash(project, &window.element)
            && self.methods == window.methods_now(providers)
    }
}

/// The hash of the Original's bytes for the memory `element`.
fn original_hash<'a>(project: Option<&'a Project>, element: &str) -> Option<&'a str> {
    let project = project?;
    let version = project.version(&project.versions().original_version_id)?;
    Some(version.elements.get(element)?.sha256.as_str())
}

#[derive(Clone, PartialEq)]
struct Target {
    session: crate::app::document::ImageSession,
    base: Option<String>,
    original: Option<String>,
    manifest: Option<String>,
    packs: Option<u64>,
}

impl Target {
    fn capture(grid: &HexGrid, project: Option<&Project>) -> Self {
        Self {
            session: grid.session,
            base: project.map(|p| p.versions().working_base_version_id.clone()),
            original: project.map(|p| p.versions().original_version_id.clone()),
            manifest: project.and_then(|p| p.manifest_fingerprint().map(str::to_owned)),
            packs: project.map(Project::pack_generation),
        }
    }

    /// Whether it is still the image and project state it was taken from. Compares in place, as this runs every frame.
    fn is_current(&self, grid: &HexGrid, project: Option<&Project>) -> bool {
        self.session == grid.session
            && self.base.as_deref() == project.map(|p| p.versions().working_base_version_id.as_str())
            && self.original.as_deref() == project.map(|p| p.versions().original_version_id.as_str())
            && self.manifest.as_deref() == project.and_then(Project::manifest_fingerprint)
            && self.packs == project.map(Project::pack_generation)
    }
}

pub(crate) struct EditGuard {
    settings: Settings,
    target: Target,
    coverage: Arc<Coverage>,
}

pub(crate) struct EditReview {
    pub(super) reverify: bool,
    pub(crate) repeat: Option<(le_core::edit::Op, le_core::edit::Source)>,
    proposal: Proposal,
    settings: Settings,
    revision: u64,
    target: Target,
    intervals: Vec<std::ops::Range<usize>>,
    at: usize,
    count: usize,
    uncertain: bool,
}

#[cfg(test)]
impl EditGuard {
    /// Every byte of a file of `len` bytes that no block reaches, and whether that is certain.
    pub(super) fn map(&self, len: usize) -> (Vec<usize>, bool) {
        ((0..len).filter(|&at| self.coverage.first_uncovered(at..at + 1).is_some()).collect(), self.coverage.uncertain())
    }
}

impl EditGuard {
    pub(crate) fn review(&self, proposal: &Proposal, revision: u64) -> Option<EditReview> {
        let coverage = &self.coverage;
        let mut intervals: Vec<std::ops::Range<usize>> = Vec::new();
        let mut first = usize::MAX;
        let mut count = 0;
        for patch in &proposal.patches {
            let end = patch.offset.checked_add(patch.after.len())?;
            let Some(start) = coverage.first_uncovered(patch.offset..end) else { continue };
            for (index, (before, after)) in patch.before.iter().zip(&patch.after).enumerate().skip(start - patch.offset) {
                let at = patch.offset + index;
                if before != after && coverage.first_uncovered(at..at + 1).is_some() {
                    if let Some(last) = intervals.last_mut().filter(|r| r.end == at) {
                        last.end += 1;
                    } else {
                        intervals.push(at..at + 1);
                    }
                    first = first.min(at);
                    count += 1;
                }
            }
        }
        (count > 0).then(|| EditReview {
            reverify: false,
            repeat: None,
            proposal: proposal.clone(),
            settings: self.settings.clone(),
            target: self.target.clone(),
            intervals,
            revision,
            at: first,
            count,
            uncertain: coverage.uncertain(),
        })
    }
}

/// Everything the coverage drawn in the hex view is worked out from. It is
/// kept in the grid beside the coverage, so a new grid starts with neither.
#[derive(PartialEq)]
pub(crate) struct CoverageBasis {
    blocks: Vec<Block>,
    len: usize,
    /// How many bytes each provider's routine stores, in block order. `None`
    /// while the provider is missing or not ready.
    widths: Vec<Option<usize>>,
}

impl CoverageBasis {
    /// Whether nothing it was made from has changed. Compares in place, as this runs every frame.
    fn is_current<'a>(&self, blocks: impl Iterator<Item = &'a Block>, len: usize, widths: &[Option<usize>]) -> bool {
        self.len == len && self.widths == widths && self.blocks.iter().eq(blocks)
    }
}

/// How many bytes each routine block's method stores, as the registry of the
/// ready providers would say it. Read each time: the providers keep no
/// revision that would mark a change.
fn widths<'a>(blocks: impl Iterator<Item = &'a Block>, providers: Providers) -> Vec<Option<usize>> {
    let mut ids = blocks.filter_map(|b| if let Algorithm::Routine { id, .. } = &b.algorithm { Some(id.as_str()) } else { None }).peekable();
    if ids.peek().is_none() {
        return Vec::new();
    }
    let ready = providers.registry.ready_checksums();
    // The last one of an id wins, as it does in the registry.
    ids.map(|id| ready.ready.iter().rev().map(|(_, r)| r.info()).find(|m| m.id == id).map(|m| m.storage_bytes)).collect()
}

/// The cover map and what it was worked out from, kept between frames.
pub(super) struct CoverMap {
    basis: CoverageBasis,
    coverage: Arc<Coverage>,
}

pub(super) struct Stamp {
    pub(super) document: DocumentStamp,
    pub(super) settings: Settings,
}

impl ChecksumWindow {
    /// The blocks that a provider computes, with who that is now. Without such
    /// a block nothing is asked of the providers and nothing is copied.
    fn methods_now(&self, providers: Providers) -> Vec<Use> {
        let routines: Vec<Block> = self.file.blocks_in(&self.element, &self.first).filter(|b| is_routine(b)).cloned().collect();
        if routines.is_empty() { Vec::new() } else { self.uses(&routines, providers) }
    }

    /// A copy of everything a check depends on besides the bytes. Made when a
    /// check or a guard begins, never each frame: see [`Settings::is_current`].
    fn settings(&mut self, project: Option<&Project>, providers: Providers) -> Settings {
        #[cfg(test)]
        {
            self.settings_builds += 1;
        }
        Settings {
            file: self.file.clone(),
            element: self.element.clone(),
            original_hash: original_hash(project, &self.element).map(str::to_owned),
            methods: self.methods_now(providers),
        }
    }

    pub(super) fn begin_check(&mut self, grid: &HexGrid, project: Option<&Project>, providers: Providers) {
        self.checked = None;
        self.selected = None;
        self.recheck.begun();
        self.stamp = Some(Stamp { document: DocumentStamp::capture(grid, project), settings: self.settings(project, providers) });
    }

    /// Run before commands, the status bar and background completion. Losing
    /// access to a provider invalidates a check even without a byte edit.
    pub(crate) fn refresh(&mut self, grid: &mut HexGrid, project: Option<&Project>, providers: Providers) {
        self.follow(grid, project, providers);
        if !self.warn_uncovered {
            self.cover = None;
            grid.checksum_guard = None;
        } else if let Some(coverage) = self.cover_map(grid.image.len(), providers) {
            // The guard is kept while what it was made from stands, and only then made again.
            let kept = grid.checksum_guard.as_ref().is_some_and(|guard| {
                Arc::ptr_eq(&guard.coverage, &coverage)
                    && guard.target.is_current(grid, project)
                    && guard.settings.is_current(self, project, providers)
            });
            if !kept {
                grid.checksum_guard =
                    Some(EditGuard { settings: self.settings(project, providers), target: Target::capture(grid, project), coverage });
            }
        } else {
            grid.checksum_guard = None;
        }
        self.show_coverage(grid, providers);
    }

    /// What the blocks leave uncovered in a file of `len` bytes, built again
    /// only when the blocks, the length or what a routine stores changed.
    /// `None` without blocks.
    pub(super) fn cover_map(&mut self, len: usize, providers: Providers) -> Option<Arc<Coverage>> {
        let in_element = || self.file.blocks_in(&self.element, &self.first);
        let widths = widths(in_element(), providers);
        if let Some(kept) = self.cover.as_ref().filter(|kept| kept.basis.is_current(in_element(), len, &widths)) {
            return Some(kept.coverage.clone());
        }
        let blocks = self.blocks();
        let registry = providers.registry.checksum_registry_for(routine_ids(&blocks));
        #[cfg(test)]
        {
            self.cover_builds += 1;
        }
        let coverage = Coverage::new(&blocks, len, &registry).map(Arc::new);
        self.cover = coverage.clone().map(|coverage| CoverMap { basis: CoverageBasis { blocks, len, widths }, coverage });
        coverage
    }

    /// Give the hex view what the blocks reach, worked out again only when
    /// something it depends on changed.
    fn show_coverage(&mut self, grid: &mut HexGrid, providers: Providers) {
        if !grid.shading.checksum_coverage {
            if grid.coverage_basis.take().is_some() {
                grid.coverage = Default::default();
            }
            return;
        }
        let in_element = || self.file.blocks_in(&self.element, &self.first);
        let len = grid.image.len();
        let widths = widths(in_element(), providers);
        if grid.coverage_basis.as_ref().is_some_and(|basis| basis.is_current(in_element(), len, &widths)) {
            return;
        }
        let blocks = self.blocks();
        // Without a routine there is nothing to ask the providers for.
        let registry = if widths.is_empty() {
            Registry::empty()
        } else {
            #[cfg(test)]
            {
                self.coverage_registries += 1;
            }
            providers.registry.checksum_registry_for(routine_ids(&blocks))
        };
        let basis = CoverageBasis { len, widths, blocks };
        grid.coverage = checksum::Reach::of(&basis.blocks, basis.len, &registry);
        grid.coverage_basis = Some(basis);
        #[cfg(test)]
        {
            grid.coverage_builds += 1;
        }
    }

    pub(super) fn review_edits(&mut self, ctx: &egui::Context, grid: &mut HexGrid, project: Option<&Project>, providers: Providers) {
        let Some(review) = &grid.coverage_review else { return };
        if review.revision != grid.image.revision()
            || !review.settings.is_current(self, project, providers)
            || !review.target.is_current(grid, project)
            || project.is_some_and(|p| !p.is_writable())
        {
            grid.coverage_review = None;
            grid.cancel_nibble();
            grid.note = Some("The image or checksum configuration changed. Review the edit again.".into());
            return;
        }
        let mut choice = None;
        let modal = dialog::modal(ctx, egui::Id::unique("checksum-edit-review")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 54.).clamp(240., 460.));
            ui.heading("Edit outside checksum coverage?");
            ui.label(review.proposal.summary());
            ui.label(format!("{} changed byte(s) outside coverage, starting at 0x{:X}.", review.count, review.at));
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.36).show_rows(
                ui,
                ui.text_style_height(&egui::TextStyle::Monospace),
                review.intervals.len(),
                |ui, rows| {
                    for i in rows {
                        let r = &review.intervals[i];
                        if r.len() == 1 {
                            ui.monospace(format!("0x{:X}", r.start));
                        } else {
                            ui.monospace(format!("0x{:X}–0x{:X} · {} bytes", r.start, r.end - 1, r.len()));
                        }
                    }
                },
            );
            if review.uncertain {
                ui.colored_label(pal().warning(), "Some checksum block information is incomplete.");
            }
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Cancel edit", true).clicked() {
                    choice = Some(false);
                }
                if dialog::primary(ui, "Apply once", true).clicked() {
                    choice = Some(true);
                }
            });
        });
        if modal.should_close() {
            choice = Some(false);
        }
        if let Some(apply) = choice
            && let Some(review) = grid.coverage_review.take()
        {
            if apply && !self.settings_on_disk(project) {
                grid.note = Some("Checksum settings changed on disk. The edit was cancelled.".into());
                grid.cancel_nibble();
            } else if apply {
                grid.note = Some(review.proposal.summary());
                grid.commit_reviewed(review.proposal, review.repeat);
                if review.reverify && grid.image.revision() != review.revision {
                    self.verify(ctx, grid, project, providers);
                }
            } else {
                grid.note = Some("Edit cancelled.".into());
                grid.cancel_nibble();
            }
        }
    }
}
