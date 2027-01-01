//! What goes with a file sent to an online service, and the results of the
//! file services (DTC tables, switching DTCs off, containers to binaries).
//!
//! Every upload says what the file is ([`UploadContext`]): the project's
//! original, a modified version of it (naming the original), or unknown, and
//! the project's vehicle, engine and ECU details. The workshop's customer
//! fields are never part of it ([`UploadContext::details_from`]).

use std::collections::BTreeMap;

use crate::ChecksumChange;

/// What the file being sent is, as far as the project knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileRole {
    /// The project's version marked Original, with stock evidence for these bytes.
    Original,
    /// Another version of a project that has an Original.
    Modified,
    /// No project, or a project without an Original.
    #[default]
    Unknown,
}

impl FileRole {
    pub fn id(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Modified => "modified",
            Self::Unknown => "unknown",
        }
    }
}

/// The original a modified file came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginalRef {
    pub sha256: String,
    pub length: u64,
    /// Bytes that differ between the original and the file sent.
    pub changed_bytes: u64,
    /// The name of the version being sent ("Stage 1 v3").
    pub version_label: String,
}

/// The project properties that may go with an upload: vehicle, engine and ECU.
/// The customer fields (`clientName`, `clientNumber`) are not among them.
pub const PROJECT_DETAIL_KEYS: &[&str] = &[
    "vehicleType",
    "vehicleNumber",
    "engine",
    "engineCode",
    "engineType",
    "ecu",
    "ecuMaker",
    "ecuModel",
    "ecuHardware",
    "ecuSoftware",
    "ecuSoftwareVersion",
    "ecuVehicleNumber",
];

/// The longest detail value sent; longer values are left out, not cut.
pub const MAX_DETAIL_CHARS: usize = 128;

/// What is said about a file when it is sent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UploadContext {
    pub role: FileRole,
    /// Set exactly when `role` is [`FileRole::Modified`].
    pub original: Option<OriginalRef>,
    /// Only keys from [`PROJECT_DETAIL_KEYS`], none empty.
    pub details: BTreeMap<String, String>,
}

impl UploadContext {
    /// A file with no project behind it.
    pub fn unknown() -> Self {
        Self::default()
    }

    /// The project's original.
    pub fn original(details: BTreeMap<String, String>) -> Self {
        Self { role: FileRole::Original, original: None, details }
    }

    /// A version made from the project's original.
    pub fn modified(original: OriginalRef, details: BTreeMap<String, String>) -> Self {
        Self { role: FileRole::Modified, original: Some(original), details }
    }

    /// The same project and details, describing a different file of it.
    pub fn with_role(&self, role: FileRole, original: Option<OriginalRef>) -> Self {
        Self { role, original: if role == FileRole::Modified { original } else { None }, details: self.details.clone() }
    }

    /// The vehicle, engine and ECU details from a project's properties.
    /// Everything else (the customer fields included) is left out, and so are
    /// empty or overlong values.
    pub fn details_from(properties: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        PROJECT_DETAIL_KEYS
            .iter()
            .filter_map(|key| {
                let value = properties.get(*key)?.trim();
                (!value.is_empty() && value.chars().count() <= MAX_DETAIL_CHARS && !value.chars().any(char::is_control))
                    .then(|| (key.to_string(), value.to_string()))
            })
            .collect()
    }

    /// The number of bytes that differ, for [`OriginalRef::changed_bytes`].
    /// Files of different lengths count every byte past the shorter one.
    pub fn changed_bytes(original: &[u8], modified: &[u8]) -> u64 {
        let common = original.iter().zip(modified).filter(|(a, b)| a != b).count();
        (common + original.len().abs_diff(modified.len())) as u64
    }
}

/// One fault code in a DTC table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DtcCode {
    /// "P0401", "U0100".
    pub code: String,
    /// The code is reported now (not switched off).
    pub on: bool,
    pub can_disable: bool,
    /// Table entries for this code.
    pub records: u32,
    /// Codes switched off with it.
    pub related: Vec<String>,
}

/// How sure the service is about the DTC tables it found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DtcFound {
    Found,
    /// More than one layout fits: ask the user to choose a candidate.
    Ambiguous,
    Unsupported,
}

/// The DTC tables found in one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DtcScan {
    pub found: DtcFound,
    /// The layout used ("VAG\BOSCH EDC17C64"): pass it back to switch codes off.
    pub profile: Option<String>,
    /// The layouts to choose from when `found` is ambiguous.
    pub candidates: Vec<String>,
    pub can_disable: bool,
    pub codes: Vec<DtcCode>,
    pub message: Option<String>,
}

/// Codes switched off: proposed changes to the file that was sent, already
/// checked against it. Checksums are not corrected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DtcOff {
    pub requested: Vec<String>,
    /// The codes the changes switch off, related codes included.
    pub affected: Vec<String>,
    pub changes: Vec<ChecksumChange>,
}

/// A flash container the service can turn into binaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerKind {
    /// WinOLS project.
    Ols,
    /// VAG FRF or SGO.
    FrfSgo,
    /// BMW 0DA.
    Bmw0da,
    /// CAT FLS or FL2.
    CatFls,
    /// Volvo/Ford VBF.
    Vbf,
}

impl ContainerKind {
    pub const ALL: [ContainerKind; 5] = [Self::Ols, Self::FrfSgo, Self::Bmw0da, Self::CatFls, Self::Vbf];

    /// The operation that converts it.
    pub fn operation(self) -> &'static str {
        match self {
            Self::Ols => "firmware.ols-to-bin",
            Self::FrfSgo => "firmware.frf-to-bin",
            Self::Bmw0da => "firmware.0da-to-bin",
            Self::CatFls => "firmware.fls-to-bin",
            Self::Vbf => "firmware.vbf-to-bin",
        }
    }

    /// The file extensions it covers, lower case, without the dot.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Ols => &["ols"],
            Self::FrfSgo => &["frf", "sgo"],
            Self::Bmw0da => &["0da"],
            Self::CatFls => &["fls", "fl2"],
            Self::Vbf => &["vbf"],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ols => "WinOLS project (OLS)",
            Self::FrfSgo => "VAG flash container (FRF/SGO)",
            Self::Bmw0da => "BMW 0DA",
            Self::CatFls => "CAT flash file (FLS)",
            Self::Vbf => "VBF flash file",
        }
    }

    /// The kind a file name's extension says it is.
    pub fn from_file_name(name: &str) -> Option<Self> {
        let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
        Self::ALL.into_iter().find(|k| k.extensions().contains(&ext.as_str()))
    }

    /// A WinOLS file belongs to whoever made it: the user confirms they may
    /// use it before it is sent.
    pub fn needs_responsibility(self) -> bool {
        self == Self::Ols
    }
}

/// The notice shown before a WinOLS file is sent.
pub const OLS_RESPONSIBILITY: &str = "WinOLS files are made by other people and other tools. Send this file only if you have the right to use it. The conversion reads what it can; check the result before you rely on it.";

/// One binary taken out of a container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedFile {
    pub name: String,
    /// Where it sits in the ECU's memory, when the container says.
    pub address: Option<u64>,
    pub bank: Option<String>,
    /// Checked against the service's SHA-256 for it.
    pub bytes: Vec<u8>,
}

/// A container turned into binaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedContainer {
    pub kind: ContainerKind,
    pub files: Vec<ExtractedFile>,
    pub warnings: Vec<String>,
    /// Read with a fallback that may be wrong (some WinOLS files).
    pub best_effort: bool,
    /// The converter's licence terms and where its source is published, to show with the result.
    pub licence: Option<String>,
    pub source_url: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn customer_fields_never_go_with_a_file() {
        let props: BTreeMap<String, String> = [
            ("clientName", "A. Customer"),
            ("clientNumber", "07700 900000"),
            ("ecu", " EDC17C64 "),
            ("engineCode", ""),
            ("vehicleType", &"x".repeat(129)),
            ("notes", "anything"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let details = UploadContext::details_from(&props);
        assert_eq!(details.into_iter().collect::<Vec<_>>(), [("ecu".to_string(), "EDC17C64".to_string())]);
    }

    #[test]
    fn a_role_change_drops_the_original_unless_modified() {
        let original = OriginalRef { sha256: "a".repeat(64), length: 4, changed_bytes: 1, version_label: "v2".into() };
        let ctx = UploadContext::modified(original.clone(), BTreeMap::new());
        assert_eq!(ctx.with_role(FileRole::Original, Some(original.clone())).original, None);
        assert_eq!(ctx.with_role(FileRole::Modified, Some(original.clone())).original, Some(original));
        assert_eq!(UploadContext::changed_bytes(&[1, 2, 3], &[1, 9, 3, 4]), 2);
    }

    #[test]
    fn containers_are_known_by_extension() {
        assert_eq!(ContainerKind::from_file_name("x.SGO"), Some(ContainerKind::FrfSgo));
        assert_eq!(ContainerKind::from_file_name("a.b.fl2"), Some(ContainerKind::CatFls));
        assert_eq!(ContainerKind::from_file_name("x.bin"), None);
        assert_eq!(ContainerKind::from_file_name("ols"), None);
        assert!(ContainerKind::Ols.needs_responsibility() && !ContainerKind::Vbf.needs_responsibility());
    }
}
