//! Evidence shown beside an imported version. Queue state is live, saved
//! results are part of the side files, and verification follows the bytes.
use super::*;
use crate::checksum_ui::ChecksumWindow;
use crate::grid::HexGrid;
use le_core::checksum::Summary;
use le_core::project::fsio::sha256_hex;
use le_services::queue::{Queue, Target};

#[derive(Default)]
pub(super) struct Evidence {
    waiting: BTreeMap<String, Pending>,
    current: Option<Checked>,
}

struct Pending {
    sha256: String,
    message: String,
}

struct Checked {
    element: String,
    session: crate::app::document::ImageSession,
    revision: u64,
    sha256: String,
    summary: Summary,
}

impl VersionsUi {
    /// Sample dynamic information only when this window is shown. An edit
    /// invalidates the report in Checksums. A new document resets VersionsUi.
    pub(crate) fn observe(&mut self, project: Option<&Project>, queue: &Queue, grid: &HexGrid, checksums: &ChecksumWindow) {
        let Some(project) = project else {
            self.evidence = Evidence::default();
            return;
        };
        let evidence = &mut self.evidence;
        evidence.waiting.clear();
        let Some(element) = project.manifest().elements.first() else { return };
        for request in queue.for_project(&project.manifest().project_id) {
            if request.project_root != project.root() || request.element_id != element.element_id {
                continue;
            }
            let message = if queue.is_sending(&request.key()) {
                "Identifying ECU…".to_string()
            } else if let Some(why) = &request.last_error {
                format!("Waiting to retry. {why}")
            } else {
                "Identification pending".to_string()
            };
            for target in &request.targets {
                let id = match target {
                    Target::Project => project.root_version_id(),
                    Target::Version { version_id } => version_id,
                };
                evidence.waiting.insert(id.to_owned(), Pending { sha256: request.sha256.clone(), message: message.clone() });
            }
        }
        if grid.element_index != project.active_index() {
            evidence.current = None;
            return;
        }
        let element = &project.active_element().element_id;
        evidence.current = checksums.current(grid).map(|reports| {
            let revision = grid.image.revision();
            let sha256 = evidence
                .current
                .take()
                .filter(|c| c.session == grid.session && &c.element == element && c.revision == revision)
                .map(|c| c.sha256)
                .unwrap_or_else(|| sha256_hex(grid.image.data()));
            Checked { element: element.clone(), session: grid.session, revision, sha256, summary: Summary::of(reports) }
        });
    }
}

impl Evidence {
    pub fn pending(&self, id: &str, hash: &str) -> Option<&str> {
        self.waiting.get(id).filter(|p| p.sha256 == hash).map(|p| p.message.as_str())
    }

    pub fn verified_blocks(&self, element: &str, hash: &str) -> Option<&Summary> {
        self.current.as_ref().filter(|c| c.element == element && c.sha256 == hash).map(|c| &c.summary)
    }
}

impl Side {
    /// A receipt for an edited working copy is evidence only for its output.
    /// Its base version may have entirely different checksum bytes.
    pub(super) fn recorded_checks(&self, v: &Version, element_id: &str) -> Option<&Receipt> {
        let stored = v.elements.get(element_id)?;
        self.receipts.iter().rev().find(|r| {
            !r.checksum_methods.is_empty()
                && r.version_id == v.version_id
                && r.element_id == element_id
                && !r.unsaved_edits
                && r.length == stored.length
                && r.image_sha256 == stored.sha256
                && r.version_sha256 == stored.sha256
        })
    }
}
