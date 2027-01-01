//! `GET /capabilities` (SPEC3 ONL-22): what the service offers this caller now.
//!
//! The list is fetched when the editor opens and again whenever it reopens after
//! a reconnect or lock, and kept until then. Only the parts the client acts on
//! are read; the rest of the document is kept as sent.

use serde_json::Value;

/// A definition format the service may convert (SPEC3 D11, ONL-20/21).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    WinolsKp,
    A2l,
    Xdf,
    /// A CSV map list that is not a WinOLS export.
    Csv,
}

impl Format {
    pub const ALL: [Format; 4] = [Format::WinolsKp, Format::A2l, Format::Xdf, Format::Csv];

    /// The ID sent as `format` and listed in `conversion.formats`.
    pub fn id(self) -> &'static str {
        match self {
            Format::WinolsKp => "winols-kp",
            Format::A2l => "a2l",
            Format::Xdf => "xdf",
            Format::Csv => "csv",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::WinolsKp => "KP",
            Format::A2l => "A2L",
            Format::Xdf => "XDF",
            Format::Csv => "generic CSV",
        }
    }

    /// File extension, lower case. Generic CSV shares `csv` with the WinOLS
    /// map list, which the client reads itself; the caller tells them apart.
    pub fn extension(self) -> &'static str {
        match self {
            Format::WinolsKp => "kp",
            Format::A2l => "a2l",
            Format::Xdf => "xdf",
            Format::Csv => "csv",
        }
    }

    /// The hosted format for a file extension, if any. `csv` is only a candidate.
    pub fn from_extension(ext: &str) -> Option<Format> {
        Format::ALL.into_iter().find(|f| f.extension().eq_ignore_ascii_case(ext))
    }

    /// The message for a format the service does not offer now.
    pub fn unavailable(self) -> String {
        format!("The current service does not offer {} conversion right now.", self.label())
    }
}

/// The parts of the capability list the client uses.
#[derive(Debug, Clone, PartialEq)]
pub struct Capabilities {
    pub api_revision: u64,
    pub conversion_available: bool,
    /// Format IDs as listed, in the server's order.
    pub conversion_formats: Vec<String>,
    pub conversion_max_bytes: Option<u64>,
    pub identification_available: bool,
    /// Older gateways omit this flag. Their lookup is tried if a VIN is available.
    pub vin_lookup_available: Option<bool>,
    /// Map-name translation Older
    /// gateways omit it; the request is then tried and a 404 reads as "not yet".
    pub translation_available: Option<bool>,
    /// Language codes the translator takes, in the server's order; empty when
    /// not listed (any code is then tried).
    pub translation_languages: Vec<String>,
    /// The whole document, for diagnostics.
    pub raw: Value,
}

impl Capabilities {
    pub fn parse(raw: Value) -> Result<Self, String> {
        if !raw.is_object() {
            return Err("the capability list is not a JSON object".into());
        }
        let conversion = &raw["conversion"];
        // Formats are strings today; accept `{ "id": … }` objects too, so a richer
        // list does not read as "nothing offered".
        let formats = conversion["formats"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|f| f.as_str().or_else(|| f["id"].as_str()))
                    .filter(|f| !f.is_empty() && f.len() <= 64)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let available = conversion["available"].as_bool().or_else(|| raw["features"]["definitionConversion"].as_bool()).unwrap_or(false);
        Ok(Self {
            api_revision: raw["apiRevision"].as_u64().unwrap_or(0),
            conversion_available: available,
            conversion_formats: formats,
            conversion_max_bytes: conversion["maxInputBytes"].as_u64(),
            identification_available: raw["identification"]["available"].as_bool().unwrap_or(false),
            vin_lookup_available: raw["features"]["vinLookup"].as_bool(),
            translation_available: raw["translation"]["available"].as_bool(),
            translation_languages: raw["translation"]["languages"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|l| l.as_str().or_else(|| l["id"].as_str()))
                        .filter(|l| !l.is_empty() && l.len() <= 12)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
            raw,
        })
    }

    /// Whether the service converts this format right now.
    pub fn converts(&self, format: Format) -> bool {
        self.conversion_available && self.conversion_formats.iter().any(|f| f == format.id())
    }

    /// The hosted formats offered now, in [`Format::ALL`] order.
    pub fn conversion_formats(&self) -> Vec<Format> {
        Format::ALL.into_iter().filter(|f| self.converts(*f)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_the_gateway_document() {
        // The shape the development gateway returns.
        let caps = Capabilities::parse(json!({
            "apiRevision": 1, "schemaRevision": 1,
            "features": { "binaryIdentification": true, "definitionConversion": true },
            "conversion": { "available": true, "formats": ["winols-kp"], "revisions": ["839"], "kinds": ["definition"],
                            "purposes": ["convert"], "maxInputBytes": 67108864, "maxResultBytes": 8388608, "inputTtlSeconds": 900 },
            "identification": { "available": true, "kinds": ["raw_element"] }
        }))
        .unwrap();
        assert!(caps.converts(Format::WinolsKp));
        assert!(!caps.converts(Format::A2l));
        assert_eq!(caps.conversion_formats(), [Format::WinolsKp]);
        assert_eq!(caps.conversion_max_bytes, Some(64 << 20));
        assert!(caps.identification_available);
    }

    #[test]
    fn an_unavailable_converter_offers_nothing_and_objects_are_accepted() {
        let off = Capabilities::parse(json!({ "conversion": { "available": false, "formats": ["a2l"] } })).unwrap();
        assert!(off.conversion_formats().is_empty());
        let objects = Capabilities::parse(json!({ "conversion": { "available": true, "formats": [{"id":"a2l"}, {"id":"xdf"}] } })).unwrap();
        assert_eq!(objects.conversion_formats(), [Format::A2l, Format::Xdf]);
        assert!(Capabilities::parse(json!([])).is_err());
    }

    #[test]
    fn extensions_map_to_formats() {
        assert_eq!(Format::from_extension("A2L"), Some(Format::A2l));
        assert_eq!(Format::from_extension("kp"), Some(Format::WinolsKp));
        assert_eq!(Format::from_extension("bin"), None);
        assert!(Format::Xdf.unavailable().contains("XDF conversion"));
    }
}
