//! Optional metadata. Return a replacement only for a file whose contents changed.

use serde_json::Value;

use super::definitions::Changes;
use super::{Geometry, Target};
use crate::checksum::{Block, ChecksumsFile};
use crate::preflight::mirrors::Rules;

impl Target<'_> {
    pub(super) fn checksums(&self, mut file: ChecksumsFile) -> Option<ChecksumsFile> {
        let before = file.blocks.len();
        let mut moved = false;
        file.blocks.retain_mut(|block| {
            if block.element_id != self.id && !(block.element_id.is_empty() && self.index == 0) {
                return true;
            }
            let old_offset = block.storage.offset;
            if move_block(block, &self.geo).is_none() {
                return false;
            }
            moved |= block.storage.offset != old_offset;
            true
        });
        (moved || before != file.blocks.len()).then_some(file)
    }

    /// A mirror pair moves whole or goes whole if either range loses bytes.
    pub(super) fn mirrors(&self, mut file: Rules) -> (Option<Rules>, Changes) {
        let mut changes = Changes::default();
        file.rules.retain_mut(|rule| {
            let mut moved = false;
            for end in [&mut rule.from, &mut rule.to] {
                if end.element != self.id {
                    continue;
                }
                let start = end.offset as u64;
                let Some(range) = start.checked_add(rule.length as u64).and_then(|last| self.geo.moved(start, last)) else {
                    changes.removed.push(rule.name.clone());
                    return false;
                };
                moved |= range.start != start;
                end.offset = range.start as usize;
            }
            changes.moved += usize::from(moved);
            true
        });
        ((changes.moved > 0 || !changes.removed.is_empty()).then_some(file), changes)
    }

    pub(super) fn identity(&self, mut record: Value) -> Option<Value> {
        self.move_identity(&mut record).then_some(record)
    }

    pub(super) fn version_identities(&self, mut file: Value) -> Option<Value> {
        let records = file.get_mut("versions")?.as_object_mut()?;
        let mut changed = false;
        for record in records.values_mut() {
            changed |= self.move_identity(record);
        }
        changed.then_some(file)
    }

    fn move_identity(&self, record: &mut Value) -> bool {
        // Records without an element ID refer to the first element.
        let mine = record.get("elementId").and_then(Value::as_str).map_or(self.index == 0, |id| id == self.id);
        mine && move_evidence(record, &self.geo)
    }
}

/// Drop an entire checksum block if any covered range, its stored value or
/// the optional complement loses bytes. A failed block is discarded by the caller.
fn move_block(block: &mut Block, geo: &Geometry) -> Option<()> {
    let value = block.algorithm.value_bytes().map_or(1, |n| if block.storage.with_complement { 2 * n } else { n }) as u64;
    let offset = block.storage.offset;
    block.storage.offset = geo.moved(offset, offset.checked_add(value)?)?.start;
    for span in &mut block.ranges {
        let range = geo.moved(span.start, span.end)?;
        span.start = range.start;
        span.end = range.end;
    }
    Some(())
}

/// Move the `offset` of each item of `result.evidence`; an item whose bytes
/// were cut keeps its value but loses its place. True if anything changed.
fn move_evidence(record: &mut Value, geo: &Geometry) -> bool {
    let Some(items) = record.get_mut("result").and_then(|r| r.get_mut("evidence")).and_then(Value::as_array_mut) else { return false };
    let mut changed = false;
    for item in items {
        let Some(offset) = item.get("offset").and_then(Value::as_u64) else { continue };
        let value_len = item.get("value").and_then(Value::as_str).map_or(1, |v| v.len() as u64);
        let len = item.get("length").and_then(Value::as_u64).unwrap_or(value_len);
        let Some(obj) = item.as_object_mut() else { continue };
        match offset.checked_add(len).and_then(|end| geo.moved(offset, end)) {
            Some(r) if r.start == offset => {}
            Some(r) => {
                obj.insert("offset".into(), Value::from(r.start));
                changed = true;
            }
            None => {
                obj.remove("offset");
                obj.remove("length");
                changed = true;
            }
        }
    }
    changed
}
