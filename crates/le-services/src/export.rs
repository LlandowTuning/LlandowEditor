//! An optional online checksum preview for one raw element. The caller owns
//! consent, the review UI and writing a new version or export file.
use crate::{ChecksumChange, OnlineServices, online::UploadContext};
use sha2::{Digest, Sha256};

/// The service validated this pair of snapshots. The preview owns no editable
/// image or file path. Read the ranges for review, then recheck both images
/// when the user accepts. An empty list means the service verified the export.
#[derive(Debug)]
pub struct ChecksumPreview {
    element: String,
    original: [u8; 32],
    export: [u8; 32],
    changes: Vec<ChecksumChange>,
}

fn hash(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

impl ChecksumPreview {
    /// Call off the UI thread, with explicit permission to retain this pair.
    /// A refusal, ambiguous match or service failure cannot produce a preview.
    pub fn check(
        service: &dyn OnlineServices,
        context: &UploadContext,
        element: &str,
        original: &[u8],
        export: &[u8],
        retain_pair: bool,
    ) -> Result<Self, String> {
        if !retain_pair {
            return Err("Saving both files requires your permission.".into());
        }
        if element.is_empty() || original.is_empty() || original.len() != export.len() || original.len() > 64 << 20 {
            return Err("Choose matching original and export images of up to 64 MiB each.".into());
        }
        let changes = service.checksum_changes(context, element, original, export, true)?;
        Self::bind(element, original, export, changes)
    }

    fn bind(element: &str, original: &[u8], export: &[u8], changes: Vec<ChecksumChange>) -> Result<Self, String> {
        // A service implementation must verify its own receipt. Independently
        // check the proposed ranges before letting any provider edit a copy.
        let mut previous_end = 0;
        for change in &changes {
            let Some(end) = change.offset.checked_add(change.before.len()) else {
                return Err("Checksum change is out of bounds.".into());
            };
            if change.offset < previous_end
                || change.before.is_empty()
                || change.before.len() != change.after.len()
                || export.get(change.offset..end) != Some(&change.before[..])
                || change.before.iter().zip(&change.after).any(|(a, b)| a == b)
            {
                return Err("Checksum changes do not match this export.".into());
            }
            previous_end = end;
        }
        Ok(Self { element: element.into(), original: hash(original), export: hash(export), changes })
    }

    pub fn changes(&self) -> &[ChecksumChange] {
        &self.changes
    }

    /// Call after explicit review and acceptance. The caller should also
    /// discard outstanding requests on project switch, sign-out or cancel.
    pub fn accepted_copy(&self, element: &str, original: &[u8], export: &[u8]) -> Result<Vec<u8>, String> {
        if self.element != element || self.original != hash(original) || self.export != hash(export) {
            return Err("The original or export changed. Check the current files again.".into());
        }
        let mut out = export.to_vec();
        for change in &self.changes {
            out[change.offset..change.offset + change.after.len()].copy_from_slice(&change.after);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn replacement(offset: usize) -> ChecksumChange {
        ChecksumChange { offset, before: vec![2], after: vec![7] }
    }

    #[test]
    fn binds_the_entire_export_and_original_even_when_no_changes_are_needed() {
        let original = [1, 2, 3];
        let export = [4, 2, 3];
        for changes in [vec![], vec![replacement(1)]] {
            let p = ChecksumPreview::bind("flash", &original, &export, changes).unwrap();
            let out = p.accepted_copy("flash", &original, &export).unwrap();
            assert_eq!(out, if p.changes().is_empty() { export } else { [4, 7, 3] });
            assert_eq!(export, [4, 2, 3]);
            assert!(p.accepted_copy("flash", &original, &[9, 2, 3]).is_err());
            assert!(p.accepted_copy("flash", &[1, 2, 9], &export).is_err());
            assert!(p.accepted_copy("eeprom", &original, &export).is_err());
        }
    }

    #[test]
    fn rejects_bad_ranges_and_declined_retention() {
        for changes in [vec![replacement(0)], vec![replacement(usize::MAX)], vec![replacement(1), replacement(1)]] {
            assert!(ChecksumPreview::bind("flash", &[1, 2], &[1, 2], changes).is_err());
        }
        let service = crate::testing::FakeServices::new();
        assert!(
            ChecksumPreview::check(&service, &UploadContext::unknown(), "flash", &[1], &[2], false).unwrap_err().contains("permission")
        );
    }
}
