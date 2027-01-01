//! A scriptable [`OnlineServices`] for tests: answers what it is given, never
//! touches a network, and records what it was asked.

use std::sync::Mutex;

use serde_json::json;

use crate::capabilities::{Capabilities, Format};
use crate::conversion::Converted;
use crate::feedback::{Delivery, Report};
use crate::identify::Outcome;
use crate::provide::{
    ConvertTarget, ConvertedElement, ConvertedFile, ConverterInfo, FileConverter, Identified, Identifier, IdentifierInfo, IdentifyInput,
    MapConverter,
};
use crate::vin::VinLookup;
use crate::{OnlineServices, Services};
use le_core::checksum::{ChecksumRoutine, Input, MethodInfo};

/// A stand-in service. Fill the public fields before sharing it
/// (see [`FakeServices::shared`]); anything left empty answers "unavailable".
#[derive(Default)]
pub struct FakeServices {
    pub project_imports: Mutex<Vec<Result<crate::project_import::Proposal, String>>>,
    /// `identify` answers, taken from the end; `Unknown` once they run out.
    pub identifications: Mutex<Vec<Outcome>>,
    /// Combined identification support and one-use map groups, keyed by review ID.
    pub identification_detector: Option<&'static str>,
    pub identification_offers: Mutex<std::collections::HashMap<String, crate::detect::DetectOutput>>,
    /// A precomputed map review that can be collected once.
    pub identification_maps: Mutex<Option<(&'static str, crate::detect::DetectOutput)>>,
    /// The proposed correction for an export, if the test provides one.
    pub checksum_changes: Mutex<Option<Vec<crate::ChecksumChange>>>,
    /// `lookup_vin` answer; `Unavailable` when `None`.
    pub vin: Mutex<Option<VinLookup>>,
    /// `convert` answers, taken from the end; an error once they run out.
    pub definitions: Mutex<Vec<Result<Vec<u8>, String>>>,
    pub conversions: Mutex<Vec<Result<Converted, String>>>,
    /// `cached_capabilities` answer.
    pub capabilities: Mutex<Option<Capabilities>>,
    /// `translate` answers, taken from the end; an error once they run out.
    pub translations: Mutex<Vec<Result<Vec<String>, String>>>,
    /// `send_feedback` answer; `Later` when `None`.
    pub delivery: Mutex<Option<Delivery>>,
    /// One line per call, e.g. `identify flash` or `convert a2l`.
    pub log: Mutex<Vec<String>>,
}

impl FakeServices {
    pub fn new() -> Self {
        Self::default()
    }

    /// A fake offering these conversion formats (by ID, as the service lists them).
    pub fn offering(formats: &[&str]) -> Self {
        let fake = Self::new();
        *fake.capabilities.lock().unwrap() =
            Capabilities::parse(json!({ "apiRevision": 1, "conversion": { "available": true, "formats": formats } })).ok();
        fake
    }

    /// The same fake as a shared handle, keeping a second handle to read its log.
    pub fn shared(self) -> (std::sync::Arc<FakeServices>, Services) {
        let fake = std::sync::Arc::new(self);
        let services: Services = fake.clone();
        (fake, services)
    }

    /// How many calls start with `prefix`.
    pub fn count(&self, prefix: &str) -> usize {
        self.log.lock().unwrap().iter().filter(|l| l.starts_with(prefix)).count()
    }

    fn note(&self, line: String) {
        self.log.lock().unwrap().push(line);
    }
}

impl OnlineServices for FakeServices {
    fn import_project_file(
        &self,
        r: &crate::project_import::Request,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<crate::project_import::Proposal, String> {
        r.check()?;
        if stop.load(std::sync::atomic::Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        self.note(format!("import project {}", r.element));
        self.project_imports.lock().unwrap().pop().unwrap_or_else(|| Err("No test project".into()))
    }

    fn related_maps(
        &self,
        r: &crate::matching::Banks<'_>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Vec<crate::matching::Relation>, String> {
        if !r.retain_inputs || stop.load(std::sync::atomic::Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        Ok(r.candidates
            .iter()
            .enumerate()
            .filter(|(_, m)| m.address != r.source.address)
            .map(|(index, _)| crate::matching::Relation { index, reason: "Synthetic bank".into() })
            .collect())
    }
    fn match_maps(
        &self,
        r: &crate::matching::Request<'_>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<crate::matching::Report, String> {
        self.note("match maps".into());
        if !r.retain_inputs || stop.load(std::sync::atomic::Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        Ok(crate::matching::Report {
            matches: le_core::compare::match_maps(r.left_maps, r.right_maps, r.left, r.right, r.offset),
            regions: 0,
        })
    }
    fn identify(&self, element_id: &str, _bytes: &[u8]) -> Outcome {
        self.note(format!("identify {element_id}"));
        self.identifications.lock().unwrap().pop().unwrap_or(Outcome::Unknown { raw: json!({ "status": "unknown" }) })
    }

    fn identification_detector_id(&self) -> Option<&'static str> {
        self.identification_detector
    }
    fn identify_with_maps(&self, element_id: &str, bytes: &[u8], retain_inputs: bool) -> Outcome {
        if !retain_inputs || self.identification_detector.is_none() {
            return Outcome::Unavailable { detail: "Missing test permission".into() };
        }
        self.note(format!("identify_with_maps {element_id} {}", bytes.len()));
        self.identifications.lock().unwrap().pop().unwrap_or(Outcome::Unavailable { detail: "No test answer".into() })
    }
    fn take_identification_maps(&self, offer: &str, _sha256: &str) -> Option<(&'static str, crate::detect::DetectOutput)> {
        self.note(format!("take_identification_maps {offer}"));
        if let Some(id) = self.identification_detector {
            return self.identification_offers.lock().unwrap().remove(offer).map(|output| (id, output));
        }
        self.identification_maps.lock().unwrap().take()
    }

    fn lookup_vin(&self, vin: &str) -> VinLookup {
        self.note(format!("lookup_vin {vin}"));
        self.vin.lock().unwrap().clone().unwrap_or(VinLookup::Unavailable { detail: "the fake has no VIN answer".into() })
    }

    fn dtc_tables(
        &self,
        _: &crate::online::UploadContext,
        element: &str,
        bytes: &[u8],
        _: Option<&str>,
    ) -> Result<crate::online::DtcScan, String> {
        self.note(format!("dtc_scan {element} {}", le_core::project::fsio::sha256_hex(bytes)));
        Err("Fake diagnostic scan completed".into())
    }

    fn dtc_off(
        &self,
        _: &crate::online::UploadContext,
        element: &str,
        bytes: &[u8],
        _: &str,
        _: &[String],
    ) -> Result<crate::online::DtcOff, String> {
        self.note(format!("dtc_edit {element} {}", le_core::project::fsio::sha256_hex(bytes)));
        Err("Fake diagnostic review completed".into())
    }

    fn checksum_changes(
        &self,
        _context: &crate::online::UploadContext,
        _element: &str,
        _original: &[u8],
        _modified: &[u8],
        _retain_pair: bool,
    ) -> Result<Vec<crate::ChecksumChange>, String> {
        self.note("checksum_changes".into());
        self.checksum_changes.lock().unwrap().clone().ok_or_else(|| "Online checksum correction is unavailable.".into())
    }

    fn convert_ltdef(&self, request: &crate::LtDefRequest<'_>) -> Result<Vec<u8>, String> {
        if !request.retain_inputs {
            return Err("No permission".into());
        }
        self.note(format!("ltdef {} {}", request.format.id(), request.element));
        self.definitions.lock().unwrap().pop().unwrap_or_else(|| Err("No test definition".into()))
    }

    fn convert(&self, format: Format, _element: &str, _image_sha: &str, _image_len: u64, _bytes: &[u8]) -> Result<Converted, String> {
        self.note(format!("convert {}", format.id()));
        let caps = self.capabilities.lock().unwrap().clone();
        if caps.is_some_and(|c| !c.converts(format)) {
            return Err(format.unavailable());
        }
        self.conversions.lock().unwrap().pop().unwrap_or_else(|| Err("the fake has no conversion answer".into()))
    }

    fn cached_capabilities(&self) -> Option<Capabilities> {
        self.capabilities.lock().unwrap().clone()
    }

    fn translate(&self, from: &str, to: &str, _texts: &[String]) -> Result<Vec<String>, String> {
        self.note(format!("translate {from} {to}"));
        self.translations.lock().unwrap().pop().unwrap_or_else(|| Err("the fake has no translation answer".into()))
    }

    fn send_feedback(&self, report: &Report) -> Delivery {
        self.note(format!("send_feedback {}", report.report_id));
        self.delivery.lock().unwrap().clone().unwrap_or(Delivery::Later { detail: "the fake does not send".into() })
    }
}

/// A checksum routine whose value is `storage_bytes` bytes of 0xAB.
pub struct FakeChecksum {
    pub id: String,
    pub storage_bytes: usize,
}

impl FakeChecksum {
    pub fn new(id: &str, storage_bytes: usize) -> Self {
        FakeChecksum { id: id.into(), storage_bytes }
    }
}

impl ChecksumRoutine for FakeChecksum {
    fn info(&self) -> MethodInfo {
        MethodInfo {
            id: self.id.clone(),
            version: "1".into(),
            name: format!("Fake {}", self.id),
            variants: Vec::new(),
            covers: String::new(),
            storage_bytes: self.storage_bytes,
            needs_original: false,
            qualified: false,
        }
    }

    fn compute(&self, _input: &Input) -> Result<Vec<u8>, String> {
        Ok(vec![0xAB; self.storage_bytes])
    }
}

/// An identifier that gives the answer it was made with.
pub struct FakeIdentifier {
    pub answer: Result<Option<Identified>, String>,
    pub contract: u32,
}

impl FakeIdentifier {
    pub fn answering(answer: Result<Option<Identified>, String>) -> Self {
        FakeIdentifier { answer, contract: 1 }
    }
}

impl Identifier for FakeIdentifier {
    fn info(&self) -> IdentifierInfo {
        IdentifierInfo { name: "Fake identifier".into(), description: String::new(), contract: self.contract }
    }

    fn identify(&self, _input: &IdentifyInput<'_>) -> Result<Option<Identified>, String> {
        self.answer.clone()
    }
}

/// A file converter for the given extensions; `accept` is what `recognises` answers.
pub struct FakeFileConverter {
    pub extensions: Vec<String>,
    pub accept: bool,
    pub contract: u32,
}

impl FakeFileConverter {
    pub fn new(extensions: &[&str], accept: bool) -> Self {
        FakeFileConverter { extensions: extensions.iter().map(|e| e.to_string()).collect(), accept, contract: 1 }
    }
}

impl FileConverter for FakeFileConverter {
    fn info(&self) -> ConverterInfo {
        ConverterInfo {
            name: "Fake file converter".into(),
            extensions: self.extensions.clone(),
            description: String::new(),
            contract: self.contract,
        }
    }

    fn recognises(&self, _file_name: &str, _head: &[u8]) -> bool {
        self.accept
    }

    fn convert(&self, file_name: &str, bytes: &[u8]) -> Result<ConvertedFile, String> {
        Ok(ConvertedFile {
            elements: vec![ConvertedElement { name: file_name.into(), base_address: None, bytes: bytes.to_vec() }],
            notes: Vec::new(),
        })
    }
}

/// A map converter for the given extensions that answers a fixed `.ltdef` text.
pub struct FakeMapConverter {
    pub extensions: Vec<String>,
    pub accept: bool,
    pub contract: u32,
    pub text: String,
}

impl FakeMapConverter {
    pub fn new(extensions: &[&str], accept: bool) -> Self {
        FakeMapConverter { extensions: extensions.iter().map(|e| e.to_string()).collect(), accept, contract: 1, text: "{}".into() }
    }
}

impl MapConverter for FakeMapConverter {
    fn info(&self) -> ConverterInfo {
        ConverterInfo {
            name: "Fake map converter".into(),
            extensions: self.extensions.clone(),
            description: String::new(),
            contract: self.contract,
        }
    }

    fn recognises(&self, _file_name: &str, _head: &[u8]) -> bool {
        self.accept
    }

    fn convert(&self, _file_name: &str, _bytes: &[u8], _target: &ConvertTarget<'_>) -> Result<String, String> {
        Ok(self.text.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fake_answers_what_it_is_given_and_logs_the_calls() {
        let fake = FakeServices::offering(&["a2l"]);
        fake.identifications.lock().unwrap().push(Outcome::Unavailable { detail: "down".into() });
        let (fake, services) = fake.shared();
        assert_eq!(services.identify("flash", b"x"), Outcome::Unavailable { detail: "down".into() });
        assert!(matches!(services.identify("flash", b"x"), Outcome::Unknown { .. }), "then the default");
        assert!(services.cached_capabilities().is_some_and(|c| c.converts(Format::A2l)));
        assert!(services.convert(Format::Xdf, "flash", "", 1, b"x").is_err());
        assert!(matches!(services.lookup_vin("WVWZZZAUZFW000001"), VinLookup::Unavailable { .. }));
        assert_eq!(fake.count("identify"), 2);
        assert_eq!(fake.count("convert xdf"), 1);
    }
}
