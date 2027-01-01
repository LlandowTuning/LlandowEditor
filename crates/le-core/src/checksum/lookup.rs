//! The checksum-method lookup (SPEC3 CHK-7, `POST /checksums/lookup`).
//!
//! The service answers which qualified method fits a file; it never says the
//! bytes pass, and moving the Original marker gives it no stock evidence. The
//! desktop still verifies the final exported bytes itself.
//!
//! These are the request and answer the desktop will send and read. The call
//! itself belongs in an extension's gateway client, behind `GET /capabilities`
//! advertising the feature.

use serde::{Deserialize, Serialize};

/// The capability name the client waits for before offering the lookup.
pub const CAPABILITY: &str = "checksum_lookup";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LookupRequest {
    pub element_id: String,
    pub sha256: String,
    pub length: u64,
    /// The identity the identification service resolved, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<serde_json::Value>,
    /// SHA-256 of the marked original and how it was identified (CHK-2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_evidence: Option<super::EvidenceSource>,
    /// Routines installed here, `id@version`.
    #[serde(default)]
    pub installed: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    Supported,
    Unsupported,
    Ambiguous,
    NeedsOriginal,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LookupAnswer {
    pub verdict: Verdict,
    #[serde(default)]
    pub methods: Vec<LookupMethod>,
    #[serde(default)]
    pub detail: String,
}

/// One qualified method the service says applies.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LookupMethod {
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub variant: String,
    /// Why it applies (identity match, layout signature).
    #[serde(default)]
    pub evidence: String,
    /// Covered blocks as the method defines them, ready to add to the project.
    #[serde(default)]
    pub blocks: Vec<super::Block>,
    #[serde(default)]
    pub needs_original: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_read_with_missing_fields() {
        let a: LookupAnswer = serde_json::from_str(r#"{"verdict":"needsOriginal"}"#).unwrap();
        assert_eq!(a.verdict, Verdict::NeedsOriginal);
        assert!(a.methods.is_empty());
        let r = LookupRequest {
            element_id: "flash".into(),
            sha256: "ab".into(),
            length: 4,
            identity: None,
            original_sha256: None,
            original_evidence: None,
            installed: vec![],
        };
        let text = serde_json::to_string(&r).unwrap();
        assert!(text.contains("\"elementId\"") && !text.contains("identity"));
    }
}
