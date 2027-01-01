//! The one rule for the `schemaVersion` every JSON file of a project folder
//! carries, so every reader says the same thing about a file it cannot read.
//!
//! - **Missing** or **0**: the file is invalid. There is no "missing means
//!   current".
//! - **Newer** than the supported version for this file: written by a newer build.
//!   [`Error::NewerSchema`] ("was written by a newer LlandowEditor (schema N;
//!   this build reads up to M)"). What a caller does with that depends on the
//!   file: essential files refuse to open, optional ones are left alone (see
//!   `docs/PROJECT-FORMAT.md`, "Format versions").
//! - **Older** than the oldest version this build reads of this file: refused
//!   with [`Error::OlderSchema`]. There is no conversion of older files.
//! - **Between the two**: read as the current shape. A file is only given an
//!   oldest version below its current one when every version from it on is the
//!   current shape with something left out (`OLDEST_..._READ` beside the
//!   file's current number). The next save writes the current number.
//!
//! [`refuse_if_newer`] is the other half: before an optional file is written,
//! a newer one already on disk is never replaced.

use std::ops::RangeInclusive;
use std::path::Path;

use serde_json::Value;

use super::{Error, SCHEMA_VERSION};

/// The version `raw` declares, checked against this build.
pub fn check(path: &Path, raw: &Value) -> Result<u32, Error> {
    check_at(path, raw, file_versions(path))
}

/// The versions of the file at `path` that this build reads, oldest to current.
fn file_versions(path: &Path) -> RangeInclusive<u32> {
    use super::attachments::{ATTACHMENTS, ATTACHMENTS_SCHEMA_VERSION, OLDEST_ATTACHMENTS_READ};
    if path.ends_with(ATTACHMENTS) { OLDEST_ATTACHMENTS_READ..=ATTACHMENTS_SCHEMA_VERSION } else { SCHEMA_VERSION..=SCHEMA_VERSION }
}

/// As [`check`], for a file whose versions the caller knows.
pub(super) fn check_at(path: &Path, raw: &Value, read: RangeInclusive<u32>) -> Result<u32, Error> {
    let invalid = |reason: &str| Error::Invalid { path: path.to_path_buf(), reason: reason.into() };
    let found = match raw.get("schemaVersion") {
        None => return Err(invalid("no schemaVersion")),
        Some(v) => v.as_u64().ok_or_else(|| invalid("schemaVersion is not a whole number"))?,
    };
    if found == 0 {
        return Err(invalid("schemaVersion 0 is not valid"));
    }
    let found = found.min(u64::from(u32::MAX)) as u32;
    if found > *read.end() {
        return Err(Error::NewerSchema { path: path.to_path_buf(), found, supported: *read.end() });
    }
    if found < *read.start() {
        return Err(Error::OlderSchema { path: path.to_path_buf(), found, oldest: *read.start() });
    }
    Ok(found)
}

/// The version `bytes` (a JSON file) declare, when they declare one that is
/// newer than this build reads.
pub fn newer_in(bytes: &[u8]) -> Option<u32> {
    let found = serde_json::from_slice::<Value>(bytes).ok()?.get("schemaVersion")?.as_u64()?;
    (found > u64::from(SCHEMA_VERSION)).then(|| found.min(u64::from(u32::MAX)) as u32)
}

/// The version of the file at `path` when it is newer than this build reads.
/// A missing or unreadable file is not newer.
pub fn newer_on_disk(path: &Path) -> Option<u32> {
    newer_in(&super::fsio::read_bounded(path, crate::limits::MAX_DEFINITION_BYTES).ok()?).filter(|v| v > file_versions(path).end())
}

/// Refuse to write over a file written by a newer build.
pub fn refuse_if_newer(path: &Path) -> Result<(), Error> {
    match newer_on_disk(path) {
        Some(found) => Err(Error::NewerSchema { path: path.to_path_buf(), found, supported: *file_versions(path).end() }),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn one_rule_for_missing_zero_newer_and_current() {
        let p = Path::new("x.json");
        assert!(matches!(check(p, &json!({})), Err(Error::Invalid { .. })));
        assert!(matches!(check(p, &json!({"schemaVersion": 0})), Err(Error::Invalid { .. })));
        assert!(matches!(check(p, &json!({"schemaVersion": "1"})), Err(Error::Invalid { .. })));
        assert!(matches!(check(p, &json!([1])), Err(Error::Invalid { .. })));
        assert!(matches!(check(p, &json!({"schemaVersion": SCHEMA_VERSION + 1})), Err(Error::NewerSchema { .. })));
        assert!(matches!(check(p, &json!({"schemaVersion": u64::MAX})), Err(Error::NewerSchema { found: u32::MAX, .. })));
        assert_eq!(check(p, &json!({"schemaVersion": SCHEMA_VERSION})).unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn only_the_versions_a_file_is_read_in_are_accepted() {
        let p = Path::new("x.json");
        let at = |n: u32| check_at(p, &json!({ "schemaVersion": n }), 3..=4);
        let e = at(2).unwrap_err();
        assert!(matches!(e, Error::OlderSchema { found: 2, oldest: 3, .. }));
        assert!(e.to_string().contains("x.json was saved by an older LlandowEditor (schema 2; the oldest this build reads is 3)"), "{e}");
        assert!(matches!(at(5), Err(Error::NewerSchema { found: 5, supported: 4, .. })));
        assert!(matches!(at(0), Err(Error::Invalid { .. })));
        assert_eq!((at(3).unwrap(), at(4).unwrap()), (3, 4));
        let list = Path::new("p").join(super::super::attachments::ATTACHMENTS);
        assert_eq!(check(&list, &json!({"schemaVersion": 1})).unwrap(), 1);
        assert_eq!(check(&list, &json!({"schemaVersion": 2})).unwrap(), 2);
        assert!(matches!(check(p, &json!({"schemaVersion": 2})), Err(Error::NewerSchema { .. })));
    }

    #[test]
    fn only_a_newer_file_is_newer() {
        assert_eq!(newer_in(br#"{"schemaVersion": 99}"#), Some(99));
        assert_eq!(newer_in(br#"{"schemaVersion": 1}"#), None);
        assert_eq!(newer_in(b"{}"), None);
        assert_eq!(newer_in(b"not json"), None);
    }
}
