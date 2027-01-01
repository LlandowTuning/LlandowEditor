use super::*;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormatVersion {
    pub major: u32,
    #[serde(default)]
    pub minor: u32,
}

/// The whole file, as typed data. A map or patch has no `elementId` in the
/// file: it is empty after [`parse`] and given the project's file by [`read`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct File {
    pub format: String,
    pub format_version: FormatVersion,
    /// Names of features a reader must understand to use the file correctly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written_by: Option<WrittenBy>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub exported_at: String,
    pub definition: Definition,
    pub target: Target,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<Memory>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty", with = "map_list")]
    pub maps: Vec<MapDef>,
    /// Number-to-text tables the maps share (feature `valueTables`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub value_tables: Vec<ValueTable>,
    /// Named addresses (feature `symbols`). A `file` symbol has no `elementId` in the file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub symbols: Vec<Symbol>,
    /// Fault code tables (feature `faultTables`). No `elementId` in the file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fault_tables: Vec<FaultTable>,
    #[serde(default, skip_serializing_if = "Vec::is_empty", with = "patch_list")]
    pub patches: Vec<PatchDef>,
}

/// `definition`: what this file is.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Definition {
    /// Stable ID of the definition (1-64 of `A-Za-z0-9-_`); the pack's ID.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// How the author allows it to be used.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub licence: String,
    /// The author's own version of the definition, e.g. `"3"`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub revision: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<String>,
    /// Language of names and descriptions (`crate::languages`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Where it came from, when imported, and what that could not carry over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PackSource>,
}

/// `target`: the binary the definition is for.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Size of the binary in bytes. Required.
    pub length: u64,
    /// Hash of the exact file the definition was made on, as hex.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sha256: String,
    /// `"big"` or `"little"`: a hint, so any other text is kept and ignored.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub byte_order: String,
    #[serde(default, skip_serializing_if = "Ecu::is_empty")]
    pub ecu: Ecu,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hardware_number: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub software_number: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub software_version: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub part_numbers: Vec<String>,
    /// Bytes that must be present for the file to be the one meant.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Check>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Ecu {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub maker: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub family: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub processor: String,
}

impl Ecu {
    pub fn is_empty(&self) -> bool {
        *self == Ecu::default()
    }
}

/// Bytes that must be at an address of the file: `{ "address": 4096, "bytes": "0A1B2C" }`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub address: u64,
    /// Hex text.
    pub bytes: String,
}

/// Serde for the `maps` list: a map's `elementId` and `potential` are not part
/// of the file (one target; only confirmed maps), so they are left out when
/// writing and an empty element ID is put back when reading.
mod map_list {
    use super::*;
    use serde::{Deserializer, Serializer, de, ser};

    pub fn serialize<S: Serializer>(maps: &[MapDef], s: S) -> Result<S::Ok, S::Error> {
        let mut out = Vec::with_capacity(maps.len());
        for m in maps {
            // A formula replaces the factor and offsets, which a reader without
            // formulas (it must refuse the file anyway) gets as the nearest line.
            let mut fitted = m.clone();
            fitted.sync_linear_fit();
            let mut v = serde_json::to_value(&fitted).map_err(ser::Error::custom)?;
            if let Some(o) = v.as_object_mut() {
                o.remove("elementId");
                o.remove("potential");
            }
            out.push(v);
        }
        out.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<MapDef>, D::Error> {
        let raw = Vec::<Value>::deserialize(d)?;
        let mut out = Vec::with_capacity(raw.len());
        for (i, mut v) in raw.into_iter().enumerate() {
            let name = v.get("name").and_then(Value::as_str).unwrap_or("").to_string();
            if let Some(o) = v.as_object_mut() {
                // A file never carries these: whatever it says is ignored.
                o.remove("potential");
                o.insert("elementId".into(), Value::String(String::new()));
            }
            out.push(serde_json::from_value(v).map_err(|e| de::Error::custom(format!("map {} (\"{name}\") is not readable: {e}", i + 1)))?);
        }
        Ok(out)
    }
}

mod patch_list {
    use super::*;
    use serde::{Deserializer, Serializer, de, ser};

    pub fn serialize<S: Serializer>(patches: &[PatchDef], s: S) -> Result<S::Ok, S::Error> {
        let mut out = Vec::with_capacity(patches.len());
        for p in patches {
            let mut v = serde_json::to_value(p).map_err(ser::Error::custom)?;
            if let Some(o) = v.as_object_mut() {
                o.remove("elementId");
            }
            out.push(v);
        }
        out.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<PatchDef>, D::Error> {
        let raw = Vec::<Value>::deserialize(d)?;
        let mut out = Vec::with_capacity(raw.len());
        for (i, mut v) in raw.into_iter().enumerate() {
            let name = v.get("name").and_then(Value::as_str).unwrap_or("").to_string();
            if let Some(o) = v.as_object_mut() {
                o.insert("elementId".into(), Value::String(String::new()));
            }
            out.push(
                serde_json::from_value(v).map_err(|e| de::Error::custom(format!("patch {} (\"{name}\") is not readable: {e}", i + 1)))?,
            );
        }
        Ok(out)
    }
}

/// A file (element) of the importing project, as a definition needs it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ElementInfo {
    pub element_id: String,
    #[serde(default)]
    pub name: String,
    pub length: u64,
    #[serde(default)]
    pub sha256: String,
}

impl ElementInfo {
    /// The elements of a project.
    pub fn of(manifest: &Manifest) -> Vec<ElementInfo> {
        manifest
            .elements
            .iter()
            .map(|e| ElementInfo { element_id: e.element_id.clone(), name: e.name.clone(), length: e.length, sha256: e.sha256.clone() })
            .collect()
    }
}

/// How a definition's target compares with the file it is put on (spec section 4).
#[derive(Clone, Debug, PartialEq)]
pub enum Fit {
    /// The hash matches: the file the definition was made on.
    Same,
    /// The length matches and every check is present.
    Fits,
    /// The length differs or a check fails; what differs, for the user, who
    /// decides whether to import anyway.
    Different(Vec<String>),
}

/// Which file of the project the maps go on, and how well it matches.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub element_id: String,
    pub element_name: String,
    pub fit: Fit,
}

/// A definition read for a project.
#[derive(Debug)]
pub struct Read {
    /// The pack, with the maps that fit the file; `skipped` lists the others.
    pub imported: Imported,
    pub placement: Placement,
    /// Things to tell the user: a file from a newer build, for one.
    pub notes: Vec<String>,
    pub target: Target,
}

/// A file read as far as the container and version rules: typed, checked, not
/// yet put on a project's file.
#[derive(Debug)]
pub struct Parsed {
    pub file: File,
    pub notes: Vec<String>,
}
