//! Identity of the image behind an operation that can outlive a frame.
//! Reopening even the same version also discards pending work in session.rs.

use crate::grid::HexGrid;
use le_core::project::Project;
use std::sync::atomic::{AtomicU64, Ordering};

/// Two windows or two opens of the same version can have identical revision
/// counters. A pending action belongs to this particular working image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ImageSession(u64);

impl ImageSession {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DocumentStamp {
    session: ImageSession,
    project: Option<(String, String, String, String)>,
    revision: u64,
}

impl DocumentStamp {
    pub fn capture(grid: &HexGrid, project: Option<&Project>) -> Self {
        let project = project.map(|p| {
            let versions = p.versions();
            (
                p.manifest().project_id.clone(),
                p.active_element().element_id.clone(),
                versions.working_base_version_id.clone(),
                versions.original_version_id.clone(),
            )
        });
        Self { session: grid.session, project, revision: grid.image.revision() }
    }

    pub fn matches(&self, grid: &HexGrid, project: Option<&Project>) -> bool {
        if self.session != grid.session || self.revision != grid.image.revision() {
            return false;
        }
        match (&self.project, project) {
            (None, None) => true,
            (Some((id, element, base, original)), Some(p)) => {
                id == &p.manifest().project_id
                    && element == &p.active_element().element_id
                    && base == &p.versions().working_base_version_id
                    && original == &p.versions().original_version_id
            }
            _ => false,
        }
    }
}
