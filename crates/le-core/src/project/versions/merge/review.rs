//! Inspect the exact proposed child, never the working drafts. Built-in
//! checks run here. Provider-only methods are recorded as unverified.
use super::*;
use crate::{
    checksum::{self, Original, Registry, Report, Status},
    preflight::{self, Finding, Review, mirrors::Rules},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeMemory {
    pub checksums: Vec<Report>,
    pub report: Review,
    digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeReview {
    pub memories: Vec<MergeMemory>,
    settings: String,
}

impl MergeReview {
    /// Unmapped bytes and visual range hints are advisory. A wrong or
    /// unavailable checksum, invalid axis or divergent mirror needs an
    /// explicit draft decision and must not be described as verified.
    pub fn needs_draft(&self) -> bool {
        self.memories.iter().any(|m| {
            m.checksums.iter().any(|r| r.status != Status::Verified)
                || m.report.findings.keys().any(|f| {
                    matches!(
                        f,
                        Finding::AxisOrder
                            | Finding::NonFinite
                            | Finding::OutsideBounds
                            | Finding::InvalidDefinition
                            | Finding::MirrorUnchecked
                            | Finding::MirrorDivergence
                    )
                })
        })
    }

    pub(super) fn record(&self) -> serde_json::Value {
        let memories: Vec<_> = self
            .memories
            .iter()
            .map(|m| {
                let checks: Vec<_> = m.checksums.iter().map(|r| (&r.block_id, r.status.label())).collect();
                let findings: BTreeMap<_, _> = m.report.findings.iter().map(|(kind, g)| (format!("{kind:?}"), g.count)).collect();
                serde_json::json!({"sha256":m.digest,"checksums":checks,"findings":findings})
            })
            .collect();
        serde_json::json!({"draft":self.needs_draft(), "configuration":self.settings,"memories":memories})
    }
}

impl VersionMerge {
    pub fn preflight(&self, project: &Project) -> Result<MergeReview, Error> {
        let refuse = |why: String| Error::VersionRefused(why);
        if self.unresolved != 0 || !self.is_current(project) {
            return Err(refuse("Resolve all changes in a current preview before checking the merged image.".into()));
        }
        let file = crate::project::checksums::load(project.root()).map_err(|e| refuse(format!("Cannot read checksum settings. {e}")))?;
        let rules = Rules::read(project);
        let settings = serde_json::to_vec(&(&file, &rules)).map_err(|e| refuse(e.to_string()))?;
        let first = &project.manifest().elements[0].element_id;
        let registry = Registry::empty();
        let mut memories = Vec::new();
        let memory = |i: usize| self.output.get(i).map(|bytes| bytes.as_slice());
        for (index, element) in project.manifest().elements.iter().enumerate() {
            let id = &element.element_id;
            let blocks: Vec<_> = file.blocks_in(id, first).cloned().collect();
            let original = Original { bytes: project.original(index), evidence: file.evidence_in(id, first) };
            let bytes = &self.output[index];
            let checksums = checksum::verify(&blocks, bytes, original, &registry);
            let local = rules.as_ref().map(|r| Rules {
                schema_version: r.schema_version,
                rules: r
                    .rules
                    .iter()
                    .filter(|rule| &rule.from.element == id || &rule.to.element == id || rule.ranges(project).is_err())
                    .cloned()
                    .collect(),
            });
            let report =
                preflight::review_images(project, index, memory, &blocks, &registry, local.as_ref().map_err(|e| *e)).map_err(refuse)?;
            memories.push(MergeMemory { checksums, report, digest: sha256_hex(bytes) });
        }
        Ok(MergeReview { memories, settings: sha256_hex(&settings) })
    }
}
