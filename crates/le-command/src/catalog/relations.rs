//! Storage relationships and tentative code-bank matches are distinct.
//! Limit comparison work, including on collections of long strided curves.
use super::*;
use le_core::maps::overlap;
use std::ops::Range;

const MAX_RELATIONS: usize = 32;
const CELL_BUDGET: usize = 4_000_000;

fn axes(map: &MapDef) -> [(&'static str, Vec<Range<usize>>); 2] {
    [("x", map.axis_ranges(AxisDir::X)), ("y", map.axis_ranges(AxisDir::Y))]
}

fn intersects(a: &[Range<usize>], b: &[Range<usize>]) -> bool {
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].end <= b[j].start {
            i += 1;
        } else if b[j].end <= a[i].start {
            j += 1;
        } else {
            return true;
        }
    }
    false
}

pub(super) fn find(ws: &Workspace<'_>, index: usize) -> Value {
    related(ws, &ws.maps[index].map, Some(index))
}

/// Temporary candidates have no project identity. Only compare storage
/// and divide the work budget across all possible findings at this offset.
pub(super) fn related(ws: &Workspace<'_>, source: &MapDef, index: Option<usize>) -> Value {
    let source_axes = axes(source);
    let mut items = Vec::new();
    let mut budget = if index.is_some() { CELL_BUDGET } else { CELL_BUDGET / super::candidates::MAX_FINDS };
    let max_items = if index.is_some() { MAX_RELATIONS } else { 8 };
    let mut complete = true;
    for (i, entry) in ws.maps.iter().enumerate() {
        let other = &entry.map;
        if Some(i) == index || other.element_id != ws.element {
            continue;
        }
        let work = source.cells().saturating_add(other.cells());
        if work > budget || items.len() == max_items {
            complete = false;
            break;
        }
        budget -= work;
        if other.validate(ws.image.len()).is_err() {
            complete = false;
            continue;
        }
        let mut shared = Vec::new();
        for (name, other_bytes) in axes(other) {
            if other_bytes.is_empty() {
                continue;
            }
            for (axis, bytes) in &source_axes {
                if intersects(bytes, &other_bytes) {
                    shared.push(json!({"axis":axis,"otherAxis":name,"sameSpans":bytes==&other_bytes}));
                }
            }
        }
        let conflict = overlap(source, other).is_some();
        let candidate = other.evidence.as_ref().and_then(|e| e.bank.as_deref());
        if !shared.is_empty() || conflict {
            items.push(json!({
                "handle":handle(i),"name":short(&other.name,120),"potential":other.potential,
                "axisStorage":shared,"overlap":conflict,"bankCandidateReason":candidate
            }));
        }
    }
    json!({"items":items,"complete":complete,"scope":"Active maps in this element. Shared storage does not establish units. Bank names come from stored evidence only."})
}
