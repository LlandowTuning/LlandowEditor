//! The export path checks decoded bytes, independently of cached editor reports.
use super::*;
use le_core::project::receipts::ChecksumMethodUse;

pub(crate) struct ExportChecks {
    file: ChecksumsFile,
    element: String,
    evidence: Option<OriginalEvidence>,
    blocks: Vec<Block>,
    registry: Registry,
    methods: Vec<ChecksumMethodUse>,
    original: Option<Vec<u8>>,
}

impl ExportChecks {
    pub(crate) fn capture(project: &Project, providers: Providers) -> Result<Self, String> {
        Self::capture_at(project, project.active_index(), providers)
    }

    pub(crate) fn capture_at(project: &Project, index: usize, providers: Providers) -> Result<Self, String> {
        let file = project::checksums::load(project.root()).map_err(|e| format!("Cannot read checksum settings. {e}"))?;
        let first = &project.manifest().elements[0].element_id;
        let element = &project.manifest().elements.get(index).ok_or("Missing project element.")?.element_id;
        let evidence = file.evidence_in(element, first).cloned();
        let blocks: Vec<_> = file.blocks_in(element, first).cloned().collect();
        let registry = providers.registry.checksum_registry_for(routine_ids(&blocks));
        let methods = blocks
            .iter()
            .map(|block| {
                let (method_id, method_version, provider) = match &block.algorithm {
                    Algorithm::Routine { id, .. } => {
                        let found = providers.registry.checksum_provider(id);
                        (
                            id.clone(),
                            found.as_ref().map(|(_, r)| r.info().version).unwrap_or_default(),
                            found.map(|(info, _)| providers.record(&info)),
                        )
                    }
                    algorithm => (format!("built-in/{}", algorithm.label()), checksum::MODULE_VERSION.to_owned(), None),
                };
                let reason = if let Algorithm::Routine { id, .. } = &block.algorithm {
                    providers.registry.checksum_unusable(id).unwrap_or_default()
                } else {
                    String::new()
                };
                ChecksumMethodUse { block: block.name.clone(), method_id, method_version, provider, state: reason }
            })
            .collect();
        let original = if evidence.is_some() && !blocks.is_empty() { project.original(index).map(<[u8]>::to_vec) } else { None };
        Ok(Self { file, element: element.clone(), evidence, blocks, registry, methods, original })
    }

    pub(crate) fn review(&self, project: &Project, bytes: &[u8]) -> Result<le_core::preflight::Review, String> {
        if self.element != project.active_element().element_id {
            return Err("Checksum settings belong to a different memory.".into());
        }
        le_core::preflight::review_with_blocks(project, bytes, &self.blocks, &self.registry)
    }

    pub(crate) fn review_images<'a>(
        &self,
        project: &Project,
        index: usize,
        memory: impl Fn(usize) -> Option<&'a [u8]>,
        rules: Result<&le_core::preflight::mirrors::Rules, &String>,
    ) -> Result<le_core::preflight::Review, String> {
        if project.manifest().elements.get(index).is_none_or(|e| e.element_id != self.element) {
            return Err("Checksum settings belong to a different memory.".into());
        }
        le_core::preflight::review_images(project, index, memory, &self.blocks, &self.registry, rules)
    }

    pub(crate) fn settings(&self) -> &ChecksumsFile {
        &self.file
    }

    pub(crate) fn matches(&self, current: &Self) -> bool {
        self.element == current.element && self.file == current.file && self.methods == current.methods && self.original == current.original
    }

    pub(crate) fn has_blocks(&self) -> bool {
        !self.blocks.is_empty()
    }

    fn original(&self) -> Original<'_> {
        Original { bytes: self.original.as_deref(), evidence: self.evidence.as_ref() }
    }

    /// Only offer a corrected file when every local block can be rechecked.
    pub(crate) fn corrected(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let checked =
            crate::services::extensions::inside(|| checksum::correct_output(&self.blocks, bytes, self.original(), &self.registry))
                .map_err(|_| STOPPED.to_owned())?;
        if let Some(reason) = checked.refused.first() {
            return Err(format!("Cannot correct the export. {reason}"));
        }
        if let Some(report) = checked.recheck.iter().find(|r| r.status != Status::Verified) {
            return Err(format!("Recheck failed for {} · {}", report.name, report.status.label()));
        }
        if checked.bytes == bytes {
            return Err("The configured blocks already verify. No corrections needed.".into());
        }
        Ok(checked.bytes)
    }

    /// No earlier UI result is evidence for the emitted bytes. A correction
    /// only counts when that block's storage actually changed and now verifies.
    pub(crate) fn verify(&self, emitted: &[u8], before: Option<&[u8]>) -> Vec<ChecksumMethodUse> {
        let reports = crate::services::extensions::inside(|| checksum::verify(&self.blocks, emitted, self.original(), &self.registry));
        self.methods
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, mut method)| {
                let corrected = before.is_some_and(|initial| {
                    self.blocks[i].storage_range(&self.registry).is_some_and(|r| initial.get(r.clone()) != emitted.get(r))
                });
                method.state = match reports.as_ref().ok().and_then(|r| r.get(i)).map(|r| &r.status) {
                    Some(Status::Verified) if corrected => "corrected and rechecked".into(),
                    Some(Status::Verified) => "verified".into(),
                    Some(Status::Invalid { .. }) => "failed: stored checksum differs".into(),
                    Some(reason) => reason.label(),
                    None => "failed: checksum routine stopped during readback".into(),
                };
                method
            })
            .collect()
    }
}
