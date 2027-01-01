//! Storage is local to a project and element. A relocated pair can have an
//! entirely different address delta from the offset of the linked views.
use std::ops::Range;
use std::path::PathBuf;

use le_core::checksum::{self, Registry};
use le_core::project::{Project, checksums};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Location {
    root: PathBuf,
    element: String,
    first: String,
}

impl Location {
    pub fn new(p: &Project, index: usize) -> Self {
        let first = p.manifest().elements.first().map(|e| e.element_id.clone()).unwrap_or_default();
        Self { root: p.root().to_owned(), element: p.manifest().elements[index].element_id.clone(), first }
    }

    pub(crate) fn read(&self, registry: &Registry) -> Result<Vec<Range<usize>>, String> {
        let config = checksums::load(&self.root).map_err(|e| format!("Cannot read checksum configuration. {e}"))?;
        let (ranges, unknown) = checksum::excluded_ranges(&config, &self.element, &self.first, registry);
        if !unknown.is_empty() {
            return Err(format!("Cannot determine checksum storage for {}. Check the configured routines.", unknown.join(", ")));
        }
        Ok(ranges)
    }
}

/// Always in the caller's side order, independent of where the tools opened.
pub(super) type Storage = [Vec<Range<usize>>; 2];

pub(super) fn read(locations: &[Location; 2], registry: &Registry) -> Result<Storage, String> {
    let a = locations[0].read(registry)?;
    let b = if locations[0] == locations[1] { a.clone() } else { locations[1].read(registry)? };
    Ok([a, b])
}

pub(crate) fn hit(ranges: &[Range<usize>], word: Range<usize>) -> bool {
    let i = ranges.partition_point(|r| r.end <= word.start);
    ranges.get(i).is_some_and(|r| r.start < word.end)
}

pub(crate) const REFUSAL: &str = "Copy blocked. A cell overlaps configured checksum storage.";
