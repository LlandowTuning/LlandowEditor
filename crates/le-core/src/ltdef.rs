//! The definition file, `.ltdef`: the map definitions for ONE binary, exported
//! and imported like a WinOLS KP. The format is specified in
//! `docs/LTDEF-FORMAT.md`; this module is its reader and writer.
//!
//! What this build reads (format versions 1.0 to 1.2) and writes (1.2, every section of the
//! spec): the container (`format`, `formatVersion`, `requires`, `writtenBy`,
//! `exportedAt`), `definition`, `target`, `memory`, `folders`, `maps` (with a
//! map's `formula`, an axis's `formula`, a map's `valueTable` and its `inputs`),
//! `valueTables`, `symbols`, `faultTables` and `patches`. A file whose
//! `requires` names a feature this build does not know is refused, naming it,
//! rather than read with something lost. To add a section: give [`File`] a
//! field for it, add its feature name to [`KNOWN_FEATURES`] (while it is only
//! planned, to [`PLANNED_FEATURES`]), and have [`required_features`] name it when
//! a file uses it.
//!
//! # Reading
//!
//! [`parse`] checks the container and the version rules (spec section 2) and
//! gives the typed [`File`]. [`read`] goes on: it compares the target with the
//! project's file (spec section 4), puts the maps on that file, leaves out the
//! ones that do not fit it, and gives a [`Pack`] with the definition's
//! metadata, ready for the usual import preview.
//!
//! # Writing
//!
//! [`export`] writes a pack of a project; [`write`] takes the target already
//! worked out ([`target_of`], [`memory_of`]).

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use self::model::{Check, Definition, Ecu, ElementInfo, File, Fit, FormatVersion, Parsed, Placement, Read, Target};
use self::reading::trimmed;
pub use self::reading::{classify, looks_like, parse, parse_converted, read, read_converted, record_source, renew_ids, required_features};
pub use self::writing::{export, file_name, file_stem, memory_of, selection, target_of, write};
use crate::faults::FaultTable;
use crate::maps::{MapDef, Memory, MemoryRegion, Origin, Pack, PackSource, RamRange, ValueTable};
use crate::patches::PatchDef;
use crate::project::fsio::{hex, now_utc, unhex};
use crate::project::{Backing, Element, Manifest, RegionKind, WrittenBy};
use crate::symbols::Symbol;
/// What an import made, and what it could not carry over.
#[derive(Debug, Clone)]
pub struct Imported {
    pub pack: Pack,
    /// Maps left out, with the reason.
    pub skipped: Vec<(String, String)>,
    /// Settings that were not carried over, with how many maps had them.
    pub losses: Vec<(String, usize)>,
    /// Maps whose values in the source differ from the bytes of the image given, if
    /// one was: a sign the list belongs to another file.
    pub differing: Vec<String>,
}

/// The file's typed form and the answers about how a target fits a project.
mod model;
/// Reading a definition file: parsing it, classifying its fit and building a pack.
mod reading;
/// Writing a definition file: the target and memory of a project, and the text.
mod writing;

pub const FORMAT: &str = "ltdef";
/// The file name ending a definition is saved with.
pub const EXTENSION: &str = "ltdef";
/// The format version this build writes. A newer major version is refused; of
/// a newer minor one, what this build does not know is ignored.
pub const FORMAT_MAJOR: u32 = 1;
pub const FORMAT_MINOR: u32 = 2;
/// The oldest minor version of major 1 that is read from a file. LlandowEditor
/// 0.0.11 writes the lowest that fits, mostly 1.0: each is 1.2 without
/// something. Raise this to refuse those files. The answers of conversion
/// services and plugins are not affected ([`parse_converted`]).
pub const OLDEST_MINOR_READ: u32 = 0;
const ROWS_REVERSED: &str = "rowsReversed";

/// Features (`requires`) this build understands. Plain maps need none.
pub const KNOWN_FEATURES: &[&str] =
    &["formula", "valueTables", "symbols", "faultTables", ROWS_REVERSED, "axisLayout", "sourceMetadata", "cumulativeAxes"];
/// Features the format names (spec section 2) that this build does not read
/// yet. A file that requires one is refused with a message that says so.
pub const PLANNED_FEATURES: &[&str] = &[];

// --- maps and patches: no `elementId`, no `potential` ----------------------

// --- the project's file ------------------------------------------------------

// --- reading -----------------------------------------------------------------

// --- writing -----------------------------------------------------------------

#[cfg(test)]
mod tests;
