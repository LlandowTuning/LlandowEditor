//! Export receipts record the exact image, encoded file, version and checksum outcomes.
//! Files are appended to the project's history only after writing.
//! The list is `receipts.json`, newest last. It is only ever added to.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::fsio::{now_utc, read_bounded, sha256_hex};
use super::{Error, Project, SCHEMA_VERSION, new_id};
use crate::limits::MAX_ATTACHMENT_BYTES;

/// The list of exports, relative to the project folder.
pub const RECEIPTS: &str = "receipts.json";

/// No verified result is available for this output.
pub const CHECKSUMS_NOT_CHECKED: &str = "not checked";

/// Job information at the time of export, independent of later library renames.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct JobIdentity {
    pub project_name: String,
    pub client_id: String,
    pub client_name: String,
    pub number: String,
}

/// One export.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub job: JobIdentity,
    pub receipt_id: String,
    pub at: String,
    /// The file written, as a full path.
    pub file: String,
    /// "Binary", "Intel HEX", "Motorola S-record".
    pub format: String,
    /// ECU address of the first byte. 0 for a binary.
    pub base_address: u64,
    pub element_id: String,
    /// The version the working copy sat on.
    pub version_id: String,
    pub version_name: String,
    /// SHA-256 of that version's bytes, as recorded in `versions.json`.
    pub version_sha256: String,
    /// The bytes exported held edits not saved as a version, so they are
    /// not that version's bytes.
    #[serde(default)]
    pub unsaved_edits: bool,
    /// SHA-256 and length of the bytes exported (before any file format).
    pub image_sha256: String,
    pub length: u64,
    /// SHA-256 of the file as written. Empty only in receipts from builds
    /// that recorded an export whose file they could not read back.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file_sha256: String,
    /// Summary of the checks made on the emitted image.
    pub checksums: String,
    /// The user acknowledged the limitations of the checks.
    pub confirmed: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user: String,
    /// Built-in blocks, provider blocks and any online result for this image.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checksum_methods: Vec<ChecksumMethodUse>,
}

/// One block or online check, including provider details where available.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChecksumMethodUse {
    /// The block's name.
    pub block: String,
    /// The method's id (the routine id the block names).
    pub method_id: String,
    /// The method's version, when its provider was there to say.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub method_version: String,
    /// What the check said: `OK`, `wrong`, `cannot be checked: ...` and so on.
    pub state: String,
    /// The provider, when it was there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<crate::provenance::ProviderRecord>,
}

/// Derive the overall state conservatively. An unknown or absent result must
/// never turn a partial check into a pass.
pub fn checksum_summary(methods: &[ChecksumMethodUse]) -> &'static str {
    let mut corrected = false;
    let mut incomplete = methods.is_empty();
    for method in methods {
        match method.state.as_str() {
            "OK" | "verified" | "verified by the online service" => {}
            "corrected and rechecked" | "corrected and rechecked by the online service" => corrected = true,
            state if state == "wrong" || state.starts_with("failed:") || state.starts_with("corrections proposed") => return "failed",
            _ => incomplete = true,
        }
    }
    if incomplete {
        CHECKSUMS_NOT_CHECKED
    } else if corrected {
        "corrected and rechecked"
    } else {
        "verified"
    }
}

/// `receipts.json`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptsFile {
    pub schema_version: u32,
    #[serde(default)]
    pub receipts: Vec<Receipt>,
}

impl Default for ReceiptsFile {
    fn default() -> Self {
        Self { schema_version: SCHEMA_VERSION, receipts: Vec::new() }
    }
}

/// What the app knows about an export it has just written.
pub struct ExportDone<'a> {
    /// The file written.
    pub file: &'a Path,
    pub format: &'a str,
    pub base_address: u64,
    /// The element exported (0 for single-element projects).
    pub element: usize,
    /// The bytes exported.
    pub image: &'a [u8],
    /// The user ticked the confirmation.
    pub confirmed: bool,
    pub user: &'a str,
    /// Outcomes for this specific output, including built-in algorithms.
    pub checksum_methods: &'a [ChecksumMethodUse],
}

const CLIENT_RECORD: &str = "clientRecordId";

impl Project {
    pub fn client_record_id(&self) -> Option<&str> {
        self.manifest.extra.get(CLIENT_RECORD)?.as_str().filter(|id| !id.is_empty())
    }

    /// Store the immutable catalogue key separately from editable job fields.
    pub fn link_client_record(&mut self, id: Option<&str>) -> Result<(), Error> {
        let mut manifest = self.manifest.clone();
        match id {
            Some(id) => {
                let parsed = uuid::Uuid::parse_str(id).map_err(|_| Error::VersionRefused("Invalid client record ID.".into()))?;
                manifest.extra.insert(CLIENT_RECORD.into(), parsed.to_string().into());
            }
            None => {
                manifest.extra.remove(CLIENT_RECORD);
            }
        }
        self.save_manifest(manifest)
    }

    pub fn job_identity(&self) -> JobIdentity {
        use crate::index::keys;
        JobIdentity {
            project_name: self.manifest.name.clone(),
            client_id: self.client_record_id().unwrap_or_default().to_owned(),
            client_name: self.manifest.properties.get(keys::CLIENT_NAME).cloned().unwrap_or_default(),
            number: self.manifest.properties.get(keys::CLIENT_NUMBER).cloned().unwrap_or_default(),
        }
    }

    /// Every export recorded, oldest first.
    pub fn receipts(&self) -> Result<Vec<Receipt>, Error> {
        self.side_file::<ReceiptsFile>(RECEIPTS).map(|f| f.receipts)
    }

    /// Record an export that has been written. Returns the receipt. An error,
    /// and no record, when the file cannot be read back.
    pub fn record_export(&mut self, done: ExportDone<'_>) -> Result<Receipt, Error> {
        let receipt = self.export_receipt(done, None)?;
        self.append_receipts([receipt.clone()])?;
        Ok(receipt)
    }

    /// The two files represent one export. Append their receipts together
    /// so the history cannot show a successful export of just one chip.
    pub fn record_export_pair(&mut self, low: ExportDone<'_>, high: ExportDone<'_>) -> Result<(), Error> {
        self.append_receipts([self.export_receipt(low, None)?, self.export_receipt(high, None)?])
    }

    /// Use exactly the file contents the caller read, decoded and checked.
    /// Reading the path again here could pair a replacement file's hash with
    /// a previous file's successful checksum results. Commit chip pairs together.
    pub fn record_readbacks<const N: usize>(&mut self, files: [(ExportDone<'_>, &[u8]); N]) -> Result<(), Error> {
        let receipts = files.into_iter().map(|(done, encoded)| self.export_receipt(done, Some(encoded))).collect::<Result<Vec<_>, _>>()?;
        self.append_receipts(receipts)
    }

    fn append_receipts(&mut self, receipts: impl IntoIterator<Item = Receipt>) -> Result<(), Error> {
        self.update_side_file(RECEIPTS, move |f: &mut ReceiptsFile| {
            f.receipts.extend(receipts);
            Ok(())
        })
    }

    fn export_receipt(&self, done: ExportDone<'_>, readback: Option<&[u8]>) -> Result<Receipt, Error> {
        let element = self.manifest.elements.get(done.element).ok_or(Error::UnknownElement(done.element))?;
        let element_id = element.element_id.clone();
        let base_id = self.versions.working_base_version_id.clone();
        let version = self.versions.version(&base_id).ok_or_else(|| Error::UnknownVersion(base_id.clone()))?;
        let version_sha256 = version.elements.get(&element_id).map(|e| e.sha256.clone()).unwrap_or_default();
        let image_sha256 = sha256_hex(done.image);
        let file_sha256 = match readback {
            Some(encoded) => sha256_hex(encoded),
            // The largest written file is the text form of an image, a few
            // times its length: the limit for a linked file holds it.
            None => sha256_hex(&read_bounded(done.file, MAX_ATTACHMENT_BYTES).map_err(|e| Error::Invalid {
                path: done.file.to_path_buf(),
                reason: format!("the exported file could not be read back, so the export was not recorded: {e}"),
            })?),
        };
        let receipt = Receipt {
            job: self.job_identity(),
            receipt_id: new_id(),
            at: now_utc(),
            file: done.file.display().to_string(),
            format: done.format.to_string(),
            base_address: done.base_address,
            element_id,
            version_id: base_id,
            version_name: version.name.clone(),
            unsaved_edits: image_sha256 != version_sha256,
            version_sha256,
            image_sha256,
            length: done.image.len() as u64,
            file_sha256,
            checksums: checksum_summary(done.checksum_methods).to_string(),
            confirmed: done.confirmed,
            user: done.user.trim().to_string(),
            checksum_methods: done.checksum_methods.to_vec(),
        };
        Ok(receipt)
    }
}
