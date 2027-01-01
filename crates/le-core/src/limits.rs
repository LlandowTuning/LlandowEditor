//! Every size and count limit the readers apply to a file they did not write,
//! in one place. A project folder or a `.ltdef` file may come from a stranger:
//! each reader checks a number it reads against one of these before it
//! allocates, loops or multiplies with it.
//!
//! The values are generous. Real definition files hold tens of thousands of
//! maps; nothing a conforming writer produces is near a limit. The published
//! specifications (`spec/ltdef/LTDEF.md` section 17 and `spec/ltproj/LTPROJ.md`
//! section 19) list the same numbers; the test
//! `the_constants_the_specifications_publish_are_the_ones_the_readers_use`
//! (`tests/hostile_input.rs`) keeps them in step.

// ---- Files ------------------------------------------------------------------

/// A `.ltdef` file, and a pack file of a project (`packs/<packId>.json`), in
/// bytes. Larger files are refused before they are read.
pub const MAX_DEFINITION_BYTES: u64 = 128 << 20;
/// Any other JSON file of a project folder (`project.json`, `versions.json`,
/// `attachments.json` and the rest), in bytes.
pub const MAX_PROJECT_JSON_BYTES: u64 = 64 << 20;
/// The journal (`working/journal`), in bytes. The writer refuses an edit that
/// would take it past this: save the edits as a version first.
pub const MAX_JOURNAL_BYTES: u64 = 256 << 20;
/// One element (one binary file of a project), in bytes.
pub const MAX_ELEMENT_BYTES: usize = 64 << 20;
/// The JSON header of a `.ltv` file, in bytes.
pub const MAX_BLOB_HEADER_BYTES: usize = 64 * 1024;
/// A linked file, in bytes.
pub const MAX_ATTACHMENT_BYTES: u64 = 256 << 20;
/// A selected WinOLS source retained intact by a project converter.
/// The returned binary images have their own, smaller element limit.
pub const MAX_OLS_BYTES: u64 = 256 << 20;
/// A native definition returned along with WinOLS images and history.
pub const MAX_OLS_DEFINITION_BYTES: u64 = 64 << 20;
const _: () = assert!(MAX_OLS_BYTES <= MAX_ATTACHMENT_BYTES && MAX_OLS_DEFINITION_BYTES <= MAX_DEFINITION_BYTES);
/// A `.ltsel` file, a colour scheme, `plugins.json`, `plugin-grants.json` and
/// other small settings or text files a user may hand round.
pub const MAX_SMALL_FILE_BYTES: u64 = 16 << 20;

// ---- A ZIP the user opens ---------------------------------------------------
//
// The editor unpacks such a ZIP into a temporary folder before it offers
// anything. These bound what a small file can make it write.

/// Files and folders listed in the ZIP.
pub const MAX_ZIP_ENTRIES: usize = 10_000;
/// The ZIP's own list of its files (the central directory), in bytes.
pub const MAX_ZIP_DIRECTORY_BYTES: u64 = 4 << 20;
/// One unpacked file, in bytes: the largest file a project keeps.
pub const MAX_ZIP_ENTRY_BYTES: u64 = MAX_ATTACHMENT_BYTES;
/// Everything unpacked from one ZIP, in bytes.
pub const MAX_ZIP_TOTAL_BYTES: u64 = 1 << 30;

// ---- Project structure -----------------------------------------------------

/// Elements (binary files) in a project.
pub const MAX_ELEMENTS: usize = 64;
/// Regions of one element.
pub const MAX_REGIONS: usize = 4_096;
/// Saved versions in a project.
pub const MAX_VERSIONS: usize = 100_000;
/// Packs in a project.
pub const MAX_PACKS: usize = 10_000;
/// Linked files in a project.
pub const MAX_ATTACHMENTS: usize = 100_000;
/// Delta ranges in one `.ltv` file: a range covers at least one byte.
pub const MAX_BLOB_RANGES: u64 = MAX_ELEMENT_BYTES as u64;

// ---- Maps and definitions --------------------------------------------------

/// Maps in a pack or a `.ltdef` file.
pub const MAX_MAPS: usize = 200_000;
/// Folder paths listed in a pack or a `.ltdef` file.
pub const MAX_FOLDERS: usize = 100_000;
/// Patches in a pack or a `.ltdef` file.
pub const MAX_PATCHES: usize = 10_000;
/// Runs in one patch.
pub const MAX_PATCH_ENTRIES: usize = 100_000;
/// `valueTexts` entries of one map.
pub const MAX_VALUE_TEXTS: usize = 10_000;
/// Translations of one map (languages other than its own).
pub const MAX_TRANSLATIONS: usize = 64;
/// Potential maps a pack keeps as dismissed.
pub const MAX_DISMISSED: usize = 200_000;
/// Cells of one map (`columns` x `rows`).
pub const MAX_CELLS: usize = 65_536;
/// Value tables in a pack.
pub const MAX_VALUE_TABLES: usize = 1_000;
/// Entries of one value table.
pub const MAX_VALUE_TABLE_ENTRIES: usize = 10_000;
/// Bytes of the tooltip of one entry of a value table.
pub const MAX_VALUE_TOOLTIP: usize = 1_024;
/// Symbols in a pack.
pub const MAX_SYMBOLS: usize = 10_000;
/// Fault tables in a pack.
pub const MAX_FAULT_TABLES: usize = 100;

// ---- Text -------------------------------------------------------------------

/// A name, symbol, unit, language text, file name, identifier-like label: bytes.
pub const MAX_NAME_BYTES: usize = 1_024;
/// A folder path: bytes.
pub const MAX_PATH_TEXT_BYTES: usize = 4_096;
/// A description, comment, note or licence text: bytes.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;
/// A single path component taken from a file (an attachment's file name): bytes.
pub const MAX_FILE_NAME_BYTES: usize = 255;
/// An identifier that becomes a file or folder name: characters.
pub const MAX_ID_LEN: usize = 64;
