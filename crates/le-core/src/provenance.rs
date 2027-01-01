//! Who made a result: the provider of a service (a plugin, a compiled-in
//! extension) as it is written into a project, so that a file says exactly
//! which program and which version converted it, identified it or checked it.
//!
//! The editor's service registry has its own type for this (`le-services`
//! `ProviderInfo`); this one is the saved form. It lives here because the
//! project files that hold it are read and written by this crate.

use serde::{Deserialize, Serialize};

/// [`ProviderRecord::source`] of a plugin.
pub const PLUGIN: &str = "plugin";
/// [`ProviderRecord::source`] of a compiled-in extension.
pub const EXTENSION: &str = "extension";
/// [`ProviderRecord::source`] of something part of the editor.
pub const BUILT_IN: &str = "built in";

/// Which provider, which version of it and which contract of its kind made
/// something. Written as `{ "id", "name", "version", "source", "pluginHash", "contract" }`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRecord {
    /// The provider's id; a plugin's is `<plugin id>/<service id>`.
    pub id: String,
    /// The name shown to the user.
    pub name: String,
    /// The plugin's or extension's version.
    pub version: String,
    /// `plugin`, `extension` or `built in`.
    pub source: String,
    /// For a plugin: the hash of the plugin's files when it was used (the hash
    /// its grant is given for). Absent for anything else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_hash: Option<String>,
    /// The contract version of the service's kind in use.
    pub contract: u32,
}

impl ProviderRecord {
    /// "plugin Hex dump text 1.0.0", for a sentence.
    pub fn label(&self) -> String {
        format!("{} {} {}", self.source, self.name, self.version).trim().to_string()
    }
}

/// How a file was turned into the binary a project holds: kept with the copy
/// of the original file (`attachments/attachments.json`, `conversion`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Conversion {
    pub provider: ProviderRecord,
    /// The binary of the file that was used, when it held several.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub element: String,
    /// What the converter said about the conversion.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}
