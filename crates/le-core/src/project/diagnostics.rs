//! Read-only diagnostic results for a particular memory and exact set of bytes.
//! A report is independent of the Original's identity and of undoable pack edits.
use std::collections::BTreeSet;
use std::path::Path;

use super::{Error, ExtraFields, MAX_ELEMENT_BYTES, Project, SCHEMA_VERSION, is_safe_id, sha256_hex};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const FILE: &str = "diagnostics.json";

/// Attribution across all saved reports for one memory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DiagnosticSource {
    /// None of the reports records a detector ID.
    Legacy,
    /// All reports record this detector ID.
    Provider(String),
    /// Different IDs, or a combination of attributed and legacy reports.
    Mixed,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiagnosticsFile {
    schema_version: u32,
    entries: Vec<Entry>,
    #[serde(flatten)]
    extra: ExtraFields,
}

impl Default for DiagnosticsFile {
    fn default() -> Self {
        Self { schema_version: SCHEMA_VERSION, entries: Vec::new(), extra: ExtraFields::new() }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    element_id: String,
    length: u64,
    sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    provider_id: Option<String>,
    tables: Value,
    #[serde(flatten)]
    extra: ExtraFields,
}

fn invalid(root: &Path) -> Error {
    Error::Invalid { path: root.join(FILE), reason: "Invalid diagnostic table or image reference.".into() }
}

fn text(value: &Value, max: usize) -> bool {
    value.as_str().is_some_and(|s| s.chars().count() <= max && !s.chars().any(char::is_control))
}

// Stable detector ID or a plugin's <plugin>/<service> pair. This field
// is display metadata only and cannot be used to launch a provider.
fn valid_provider(id: &str) -> bool {
    let part = |s: &str| {
        (1..=64).contains(&s.len())
            && !s.starts_with('.')
            && !s.ends_with('.')
            && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
    };
    match id.split_once('/') {
        Some((plugin, service)) => part(plugin) && part(service),
        None => part(id),
    }
}

fn valid_code(row: &Value, length: u64) -> bool {
    let range = match (&row["address"], &row["length"]) {
        (Value::Null, Value::Null) => true,
        (a, n) => a.as_u64().zip(n.as_u64()).is_some_and(|(a, n)| a < length && n > 0 && n <= length - a),
    };
    range
        && text(&row["code"], 32)
        && row["code"] != ""
        && text(&row["state"], 64)
        && row["state"] != ""
        && ["source", "group"].iter().all(|k| row[*k].is_null() || text(&row[*k], 128))
        && (row["row"].is_null() || row["row"].is_u64())
        && (row["maskAddress"].is_null() || row["maskAddress"].as_u64().is_some_and(|a| a < length && length - a >= 2))
}

fn valid_location(row: &Value, length: u64) -> bool {
    let Some((a, b)) = row["address"].as_u64().zip(row["end"].as_u64()) else { return false };
    a < b
        && b <= length
        && ["columns", "rows"].iter().all(|k| matches!(row[*k].as_u64(), Some(1..=4096)))
        && text(&row["name"], 256)
        && text(&row["storage"], 64)
        && ["source", "code"].iter().all(|k| row[*k].is_null() || text(&row[*k], 128))
}

fn valid_tables(tables: &Value, length: u64) -> bool {
    tables["state"] == "ready"
        && tables["dtcs"].as_array().is_some_and(|rows| rows.len() <= 65536 && rows.iter().all(|r| valid_code(r, length)))
        && tables["maps"].as_array().is_some_and(|rows| rows.len() <= 20000 && rows.iter().all(|r| valid_location(r, length)))
}

impl DiagnosticsFile {
    fn validate(&self, root: &Path) -> Result<(), Error> {
        let mut seen = BTreeSet::new();
        for entry in &self.entries {
            if !is_safe_id(&entry.element_id)
                || entry.provider_id.as_deref().is_some_and(|id| !valid_provider(id))
                || entry.length == 0
                || entry.length > MAX_ELEMENT_BYTES as u64
                || entry.sha256.len() != 64
                || !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                || !seen.insert((&entry.element_id, &entry.sha256))
                || !valid_tables(&entry.tables, entry.length)
            {
                return Err(invalid(root));
            }
        }
        Ok(())
    }
}

impl Project {
    pub(super) fn check_diagnostics(&mut self) -> Result<(), Error> {
        let (file, fingerprint) = super::versions::read_side_file::<DiagnosticsFile>(&self.root, FILE)?;
        self.known.insert(FILE.into(), fingerprint);
        file.validate(&self.root)
    }

    /// Cheap availability hint. The actual read also checks the memory and digest.
    pub fn has_diagnostic_reports(&self) -> bool {
        self.known.get(FILE).is_some_and(Option::is_some)
    }

    /// Last known digest of the side file, without reading the file or hashing
    /// working bytes. Cache the provider by this revision and active element ID.
    pub fn diagnostic_revision(&self) -> Option<String> {
        self.known.get(FILE)?.as_ref().map(|f| f.sha256.clone())
    }

    /// Attribution for the active memory, or None when that memory has no
    /// reports. Always use diagnostic_table to open an exact image match.
    pub fn diagnostic_source(&self) -> Result<Option<DiagnosticSource>, Error> {
        if !self.has_diagnostic_reports() {
            return Ok(None);
        }
        let file: DiagnosticsFile = self.side_file(FILE)?;
        file.validate(&self.root)?;
        let element = self.active_element();
        let mut reports = file.entries.into_iter().filter(|e| e.element_id == element.element_id);
        let Some(first) = reports.next() else { return Ok(None) };
        if reports.any(|e| e.provider_id != first.provider_id) {
            return Ok(Some(DiagnosticSource::Mixed));
        }
        Ok(Some(first.provider_id.map_or(DiagnosticSource::Legacy, DiagnosticSource::Provider)))
    }

    /// The registered detector ID when every report agrees.
    pub fn diagnostic_provider(&self) -> Result<Option<String>, Error> {
        Ok(match self.diagnostic_source()? {
            Some(DiagnosticSource::Provider(id)) => Some(id),
            _ => None,
        })
    }

    /// Read only the current element's report. Matching versions can share one
    /// result, and restoring the exact bytes makes a previous report usable again.
    pub fn diagnostic_table(&self, image: &[u8]) -> Result<Option<Value>, Error> {
        let file: DiagnosticsFile = self.side_file(FILE)?;
        file.validate(&self.root)?;
        let element = self.active_element();
        if file.entries.is_empty() || image.len() as u64 != element.length {
            return Ok(None);
        }
        let digest = sha256_hex(image);
        Ok(file
            .entries
            .into_iter()
            .find(|e| e.element_id == element.element_id && e.length == element.length && e.sha256 == digest)
            .map(|e| e.tables))
    }

    /// Store a completed report, including a successful empty result. Only table
    /// fields survive. Account details, upload handles and map offers stay out.
    pub fn save_diagnostic_table(&mut self, image: &[u8], tables: &Value) -> Result<(), Error> {
        self.save_diagnostic_table_from(image, tables, None)
    }

    /// The caller supplies the registered detector ID, never a label or
    /// token from the remote response. Unattributed reports stay readable.
    pub fn save_diagnostic_table_from(&mut self, image: &[u8], tables: &Value, provider_id: Option<&str>) -> Result<(), Error> {
        let element = self.active_element();
        let length = element.length;
        if image.len() as u64 != length || !valid_tables(tables, length) || provider_id.is_some_and(|id| !valid_provider(id)) {
            return Err(invalid(&self.root));
        }
        let element_id = element.element_id.clone();
        let sha256 = sha256_hex(image);
        let provider_id = provider_id.map(str::to_owned);
        let tables = json!({"state": "ready", "maps": tables["maps"], "dtcs": tables["dtcs"]});
        let root = self.root.clone();
        self.update_side_file(FILE, |file: &mut DiagnosticsFile| {
            file.validate(&root)?;
            if let Some(existing) = file.entries.iter_mut().find(|e| e.element_id == element_id && e.sha256 == sha256) {
                existing.provider_id = provider_id;
                existing.tables = tables;
                existing.length = length;
            } else {
                file.entries.push(Entry { element_id, length, sha256, provider_id, tables, extra: ExtraFields::new() });
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
