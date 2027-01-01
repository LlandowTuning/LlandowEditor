//! Map detection, as the editor asks an extension for it.
//!
//! A [`MapDetector`] reads the bytes of the open file and proposes map
//! definitions. It is plain data in, plain data out: no UI, no project, no
//! plugin host. The editor hands the proposals to the same preview and
//! pack-update path a plugin detector uses; nothing here changes a project.
//!
//! The types mirror what a plugin detector hands the plugin host (a proposed
//! map with optional axes read from the file, and what identification says
//! about the ECU), so that converting them is lossless. They are repeated here
//! because this crate depends on neither the plugin host nor the editor core.

use std::collections::BTreeMap;
use std::ops::Range;
use std::str::FromStr;

/// How a cell is stored in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Storage {
    U8,
    /// 16-bit, high byte first (Motorola).
    U16HiLo,
    /// 16-bit, low byte first (Intel).
    U16LoHi,
    U32HiLo,
    U32LoHi,
    /// IEEE 754 single precision, high byte first.
    F32HiLo,
    F32LoHi,
}

/// Breakpoints of a proposed map, one per column (X) or row (Y).
#[derive(Clone, Debug, PartialEq)]
pub struct ProposedAxis {
    /// Explicit physical values take precedence over memory and conversion fields.
    pub fixed_values: Option<Vec<f64>>,
    pub address: u64,
    pub storage: Storage,
    pub signed: bool,
    pub factor: f64,
    pub offset: f64,
    pub name: String,
    pub unit: String,
}

impl ProposedAxis {
    /// Constants supplied by a definition. These have no editable bytes in the file.
    pub fn fixed(values: Vec<f64>) -> Self {
        Self { fixed_values: Some(values), ..Self::at(0, Storage::U8) }
    }

    /// Raw breakpoints from `address`, no conversion.
    pub fn at(address: u64, storage: Storage) -> Self {
        ProposedAxis {
            fixed_values: None,
            address,
            storage,
            signed: false,
            factor: 1.0,
            offset: 0.0,
            name: String::new(),
            unit: String::new(),
        }
    }
}

/// Optional field-level attribution for a native detector. A score describes
/// the detector match, never implicit permission to edit a map.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Evidence {
    pub method: String,
    pub confidence: Option<u8>,
    pub conflict: bool,
    pub bank: Option<String>,
    pub role: Option<String>,
    pub note: Option<String>,
}

/// A map definition a detector proposes.
#[derive(Clone, Debug, PartialEq)]
pub struct ProposedMap {
    pub evidence: Option<Evidence>,
    pub name: String,
    pub address: u64,
    pub columns: u32,
    pub rows: u32,
    pub storage: Storage,
    pub signed: bool,
    pub factor: f64,
    pub offset: f64,
    pub unit: String,
    pub symbol: String,
    pub description: String,
    /// `/`-separated folder in the detector's pack; empty for the top.
    pub folder: String,
    /// Breakpoints across the columns; `None` numbers them 0, 1, 2, ...
    pub x_axis: Option<ProposedAxis>,
    /// Breakpoints down the rows.
    pub y_axis: Option<ProposedAxis>,
    /// The values are stored a column at a time (down the rows first).
    pub column_major: bool,
    /// The first stored row belongs to the final Y breakpoint. The axis
    /// stays in its original order.
    pub rows_reversed: bool,
}

impl ProposedMap {
    /// A map with no conversion and no folder.
    pub fn new(name: impl Into<String>, address: u64, columns: u32, rows: u32, storage: Storage) -> Self {
        ProposedMap {
            evidence: None,
            name: name.into(),
            address,
            columns,
            rows,
            storage,
            signed: false,
            factor: 1.0,
            offset: 0.0,
            unit: String::new(),
            symbol: String::new(),
            description: String::new(),
            folder: String::new(),
            x_axis: None,
            y_axis: None,
            column_major: false,
            rows_reversed: false,
        }
    }
}

/// What identification says about the ECU of the open file. Every field may
/// be missing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EcuFacts {
    pub maker: Option<String>,
    pub model: Option<String>,
    pub processor: Option<String>,
    /// "big" (Motorola, HiLo) or "little" (Intel, LoHi).
    pub byte_order: Option<String>,
}

impl EcuFacts {
    /// `Some(true)` for big-endian, `Some(false)` for little-endian, `None`
    /// when the byte order is not known.
    pub fn big_endian(&self) -> Option<bool> {
        match self.byte_order.as_deref() {
            Some("big") => Some(true),
            Some("little") => Some(false),
            _ => None,
        }
    }
}

/// One parameter a detector takes, as a form field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParamInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub default: &'static str,
}

/// Optional presentation hints for a detector's parameters. A provider
/// without hints still gets a text field with its original label and value.
#[derive(Clone, Copy, Debug, Default)]
pub struct ParamUi {
    /// Short form label. The full parameter label remains available as help.
    pub label: Option<&'static str>,
    /// Stored value and display label for each option. Empty means free text.
    pub choices: &'static [(&'static str, &'static str)],
    /// Show only when the named parameter has one of these stored values.
    pub visible_when: Option<(&'static str, &'static [&'static str])>,
    /// Keep this field visible while advanced options are collapsed.
    pub main: bool,
    /// Require a non-empty value while the field applies to the current method.
    pub required: bool,
    /// Allow multiple lines of free text.
    pub multiline: bool,
}

/// What a detector is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DetectorInfo {
    /// Stable identifier. With `pack` it names the pack the detector owns
    /// (`<id>:<pack>`), so it must not change once projects hold its maps.
    pub id: &'static str,
    /// Shown to the user, e.g. on the map list's Detect button.
    pub name: &'static str,
    /// The name of the pack (map list) the proposed maps go in.
    pub pack: &'static str,
    pub params: &'static [ParamInfo],
}

/// What a detector works on.
pub struct DetectInput<'a> {
    /// The open file's bytes.
    pub image: &'a [u8],
    /// Where to look: the whole file, or the user's selection.
    pub ranges: &'a [Range<usize>],
    pub ecu: &'a EcuFacts,
    /// The user's values for the detector's params, by id.
    pub params: &'a BTreeMap<String, String>,
}

impl DetectInput<'_> {
    /// A parameter parsed as `T`, or `default` when it is empty or absent.
    pub fn param<T: FromStr>(&self, id: &str, default: T) -> Result<T, String> {
        match self.params.get(id).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            None => Ok(default),
            Some(s) => s.parse().map_err(|_| format!("\"{s}\" is not a valid value for {id}")),
        }
    }
}

/// What a detector found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DetectOutput {
    pub maps: Vec<ProposedMap>,
    /// Lines for the Plugins window's console.
    pub log: Vec<String>,
}

/// Context for an approved scan of a particular element. The provider must
/// reject requests without consent. Ranges limit analysis, not the upload.
pub struct ScanContext {
    pub element: String,
    pub cursor: usize,
    pub storage: Storage,
    pub signed: bool,
    pub retain_inputs: bool,
    pub cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// A map detector an extension offers. [`detect`](MapDetector::detect) blocks
/// for as long as the scan takes: the editor calls it off the UI thread. It
/// reads nothing but its input and proposes; it never changes the project.
pub trait MapDetector: Send + Sync {
    fn info(&self) -> DetectorInfo;

    /// Display hints only. Validation and recognition remain with the provider.
    fn parameter_ui(&self, _id: &str) -> ParamUi {
        ParamUi::default()
    }

    /// The account must provide the matching identification service.
    /// Never fall back to running this as a structural scan.
    fn requires_identification(&self) -> bool {
        false
    }

    /// Optional display title for newly detected maps. The pack key in
    /// DetectorInfo stays stable so existing projects keep their ownership.
    fn pack_title(&self) -> Option<&'static str> {
        None
    }

    /// Whether a scan can transmit data to an online service. The editor
    /// uses this to identify online sources during a scan.
    /// Remote detectors and adapters around them must report this even
    /// when a particular request could be served from a cache.
    fn uses_network(&self) -> bool {
        false
    }

    /// Explicit scan routed by the signed-in account extension. A provider
    /// that cannot use a selection must decline it before any transfer.
    fn supports_selection(&self) -> bool {
        false
    }

    /// Some methods require a selected range even when the detector also
    /// supports whole-file searches. Check before requesting an upload.
    fn needs_selection(&self, _params: &BTreeMap<String, String>) -> bool {
        false
    }

    fn cursor_defaults(&self) -> Option<BTreeMap<String, String>> {
        None
    }
    fn profile_example(&self) -> Option<&'static str> {
        None
    }
    fn detect_for(&self, input: &DetectInput<'_>, context: &ScanContext) -> Result<DetectOutput, String> {
        if !context.retain_inputs || context.cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Err("Scan cancelled or permission missing.".into());
        }
        self.detect(input)
    }

    /// Find maps. An `Err` is shown to the user and changes nothing.
    fn detect(&self, input: &DetectInput<'_>) -> Result<DetectOutput, String>;
}
