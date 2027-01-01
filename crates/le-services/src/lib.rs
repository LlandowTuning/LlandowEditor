//! LlandowEditor: the contract between the editor and the online services.
//!
//! Service providers supply their own transport. This crate defines
//! the data and operations shared by the editor and providers.
//!
//! - the plain data types and the offline logic around them: [`identify`],
//!   [`vin`], [`conversion`], [`capabilities`], [`translation`], [`feedback`]
//!   (with its on-disk outbox) and [`queue`] (identification waiting for the
//!   service, kept in a local file);
//! - [`provide`], the services a provider (a plugin, an extension) offers the
//!   editor, and the [`ServiceRegistry`] that holds them;
//! - [`OnlineServices`], the one handle the app uses for every online call;
//! - [`ui::Extension`], what the app asks of an account extension, including
//!   a cover over the editor while it is not signed in, the
//!   services handle, a few status texts and, optionally, a local
//!   [`detect::MapDetector`]. An extension is offered to the
//!   editor as a [`ui::ExtensionFactory`].
//!
//! There is no network, signing, credential or keyring code here. An
//! extension supplies an implementation. Without one the editor skips these
//! account services.

pub mod capabilities;
pub mod conversion;
pub mod detect;
pub mod export;
pub mod feedback;
pub mod identify;
pub mod input;
pub mod matching;
pub mod online;
pub mod project_import;
pub mod provide;
pub mod queue;
pub mod translation;
pub mod ui;
pub mod vin;

#[cfg(any(test, feature = "test-util"))]
pub mod testing;

pub use provide::{
    ConvertTarget, ConvertedElement, ConvertedFile, ConverterInfo, FileConverter, Identified, Identifier, IdentifierInfo, IdentifyInput,
    MapConverter, ProviderInfo, ProviderSource, ProviderState, Ready, ServiceKind, ServiceRegistry, Skipped,
};

use std::sync::Arc;

use crate::capabilities::{Capabilities, Format};
use crate::conversion::Converted;
use crate::feedback::{Delivery, Report};
use crate::identify::Outcome;
use crate::online::{ContainerKind, DtcOff, DtcScan, ExtractedContainer, UploadContext};
use crate::vin::VinLookup;

/// A proposed replacement in the modified file. Review against the exact submitted
/// version before applying it. Both byte strings have the same length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksumChange {
    pub offset: usize,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
}

/// The retained converter takes WinOLS CSV, distinct from generic CSV import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LtDefFormat {
    A2l,
    WinolsKp,
    WinolsCsv,
    Xdf,
    RomRaider,
    Native,
    BinToolz,
}

impl LtDefFormat {
    pub fn id(self) -> &'static str {
        match self {
            Self::A2l => "a2l",
            Self::WinolsKp => "kp",
            Self::WinolsCsv => "csv",
            Self::Xdf => "xdf",
            Self::RomRaider => "romraider",
            Self::Native => "ltdef",
            Self::BinToolz => "btp",
        }
    }
}

/// Address information supplied by the user for an A2L that needs it.
#[derive(Debug, Clone, Copy)]
pub enum LtDefAddress<'a> {
    Automatic,
    Base(u64),
    /// Processor start, file offset and byte length, in that order.
    Segments(&'a [(u64, u64, u64)]),
}

/// Both inputs and the result are retained. Confirm that per submission.
pub struct LtDefRequest<'a> {
    pub element: &'a str,
    pub format: LtDefFormat,
    pub definition: &'a [u8],
    pub binary: &'a [u8],
    pub address: LtDefAddress<'a>,
    /// Keeping a copy of both files is the condition of importing online:
    /// the user agrees before the request is made.
    pub retain_inputs: bool,
    /// What the binary is (original or modified) and the project's details.
    pub context: &'a UploadContext,
}

/// Every online call the editor makes. All of them block: call them off the
/// UI thread. Each one fails cleanly (an `Unavailable` outcome, an `Err`,
/// `Delivery::Later`) while the service cannot be used, for instance when
/// nobody is signed in, so callers need no separate check.
pub trait OnlineServices: Send + Sync {
    /// Capability for formats delivered as complete native projects.
    fn supports_native_project(&self, _format: project_import::Format) -> bool {
        false
    }

    /// Materialise the approved selection from the signed result, without
    /// issuing a second upload. The caller checks the returned .ltproj.
    fn native_project(&self, _selection: &project_import::NativeSelection<'_>) -> Result<Box<dyn project_import::NativeProject>, String> {
        Err("Native project conversion is unavailable.".into())
    }

    /// Returns an immutable proposal from the account provider for review.
    fn import_project_file(
        &self,
        _request: &project_import::Request,
        _cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<project_import::Proposal, String> {
        Err("Project import is unavailable. Enable an import provider and sign in.".into())
    }

    /// Identify one element of a project by its bytes (see [`identify`]).
    fn identify(&self, element_id: &str, bytes: &[u8]) -> Outcome;

    /// Registered detector that returns both identity and map reviews.
    /// This local declaration must not issue a network request.
    fn identification_detector_id(&self) -> Option<&'static str> {
        None
    }

    /// Disclose the recipient and how the service uses the selected memory before consent.
    fn identification_upload_notice(&self) -> &'static str {
        "The identification service receives the entire working image and may retain it. Cancelling the review cannot recall a submitted image."
    }

    /// Identify a whole working element and return independently reviewable map
    /// groups. Requires new consent for this submission, including retention.
    /// Never invoked by the automatic identification queue.
    fn identify_with_maps(&self, _element_id: &str, _bytes: &[u8], _retain_inputs: bool) -> Outcome {
        Outcome::Unavailable { detail: "Combined identification and map recognition are unavailable.".into() }
    }

    /// Stop before a pending upload or result handoff when a review is cancelled.
    fn identify_with_maps_cancellable(
        &self,
        element: &str,
        bytes: &[u8],
        retain: bool,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> Outcome {
        if !retain || cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Outcome::Unavailable { detail: "Identification cancelled or permission missing.".into() };
        }
        self.identify_with_maps(element, bytes, retain)
    }

    /// Collect a pending review from a completed identification, without making another request.
    /// The returned detector ID names the registered provider that owns these proposals.
    fn take_identification_maps(&self, _offer: &str, _sha256: &str) -> Option<(&'static str, detect::DetectOutput)> {
        None
    }

    /// Bind a pending identification review to the active element as well as its image.
    fn take_identification_maps_for(&self, offer: &str, sha256: &str, _element: &str) -> Option<(&'static str, detect::DetectOutput)> {
        self.take_identification_maps(offer, sha256)
    }

    /// Match two explicitly selected sides. Never invoked on document open.
    fn related_maps(
        &self,
        _request: &matching::Banks<'_>,
        _cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Vec<matching::Relation>, String> {
        Err("Sign in to a map provider to find related maps.".into())
    }

    fn match_maps(
        &self,
        _request: &matching::Request<'_>,
        _cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<matching::Report, String> {
        Err("Map matching requires a compatible provider.".into())
    }

    /// An explicit map scan with file, selection, signed-in provider and lifetime.
    fn recognise(
        &self,
        _provider: &str,
        _input: &detect::DetectInput<'_>,
        _scan: &detect::ScanContext,
    ) -> Result<detect::DetectOutput, String> {
        Err("Map recognition is unavailable.".into())
    }

    /// Request named public map proposals for a whole element.
    fn public_maps(&self, _context: &UploadContext, _element: &str, _bytes: &[u8]) -> Result<detect::DetectOutput, String> {
        Err("Public map detection is unavailable.".into())
    }

    /// Request structural map proposals for one user-selected file.
    fn scan_maps(&self, _context: &UploadContext, _element: &str, _bytes: &[u8]) -> Result<detect::DetectOutput, String> {
        Err("Online map detection is unavailable.".into())
    }

    /// Exact LTDef 1.0 bytes for the ordinary definition reader and import preview.
    fn convert_ltdef(&self, _request: &LtDefRequest<'_>) -> Result<Vec<u8>, String> {
        Err("Online LTDef conversion is unavailable.".into())
    }

    /// A per-request cancellation flag, including while signed jobs are polling.
    fn import_definition(&self, request: &LtDefRequest<'_>, cancelled: &Arc<std::sync::atomic::AtomicBool>) -> Result<Vec<u8>, String> {
        if !request.retain_inputs || cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Err("Import cancelled or consent missing.".into());
        }
        self.convert_ltdef(request)
    }

    /// Request a preview after the user accepts saving both files. A verified
    /// file that needs no changes returns an empty list.
    /// `context` describes the project; the two files go as its original and
    /// as a modified version of it.
    fn checksum_changes(
        &self,
        _context: &UploadContext,
        _element: &str,
        _original: &[u8],
        _modified: &[u8],
        _retain_pair: bool,
    ) -> Result<Vec<ChecksumChange>, String> {
        Err("Online checksum correction is unavailable.".into())
    }

    /// Find the DTC tables in one file. `profile` picks a layout the service
    /// offered as a candidate; `None` lets it choose.
    fn dtc_tables(&self, _context: &UploadContext, _element: &str, _bytes: &[u8], _profile: Option<&str>) -> Result<DtcScan, String> {
        Err("Online DTC detection is unavailable.".into())
    }

    /// Switch DTCs off: proposed changes to `bytes`, checked against them.
    /// Checksums are not corrected; offer [`checksum_changes`](Self::checksum_changes) after.
    fn dtc_off(
        &self,
        _context: &UploadContext,
        _element: &str,
        _bytes: &[u8],
        _profile: &str,
        _codes: &[String],
    ) -> Result<DtcOff, String> {
        Err("Online DTC switch-off is unavailable.".into())
    }

    /// Turn a flash container into binaries. A WinOLS file needs
    /// `responsibility_accepted` ([`online::OLS_RESPONSIBILITY`]).
    fn extract_container(
        &self,
        _context: &UploadContext,
        _kind: ContainerKind,
        _file_name: &str,
        _bytes: &[u8],
        _responsibility_accepted: bool,
    ) -> Result<ExtractedContainer, String> {
        Err("Online container conversion is unavailable.".into())
    }

    /// Look a VIN up (see [`vin`]).
    fn lookup_vin(&self, vin: &str) -> VinLookup;

    /// Convert a definition file (KP, A2L, XDF, generic CSV) for the element
    /// whose image has this SHA-256 and length. A format the service does not
    /// offer is refused before anything is sent.
    fn convert(&self, format: Format, element: &str, image_sha: &str, image_len: u64, bytes: &[u8]) -> Result<Converted, String>;

    /// The explicitly selected older KP converter needs only the source, digest and length.
    fn import_legacy_kp(&self, request: &LtDefRequest<'_>, cancelled: &Arc<std::sync::atomic::AtomicBool>) -> Result<Converted, String> {
        if !request.retain_inputs || request.format != LtDefFormat::WinolsKp || cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Err("Select KP and confirm the upload first.".into());
        }
        Err("This provider does not offer legacy KP conversion.".into())
    }

    /// The service's capability list as last fetched, without waiting. `None`
    /// until the first fetch of this session has answered.
    fn cached_capabilities(&self) -> Option<Capabilities>;

    /// Translate `texts` from `from` to `to`: one answer per text, in order.
    fn translate(&self, from: &str, to: &str, texts: &[String]) -> Result<Vec<String>, String>;

    /// Send one feedback or crash report (see [`feedback`]).
    fn send_feedback(&self, report: &Report) -> Delivery;
}

/// The shared handle to the online services. Cheap to clone.
pub type Services = Arc<dyn OnlineServices>;
