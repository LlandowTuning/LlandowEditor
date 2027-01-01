//! `plugin.toml`: what a plugin is, what it asks for and what it offers.

use std::collections::BTreeSet;
use std::fmt;

use le_services::ServiceKind;
use serde::{Deserialize, Serialize};

/// The user approves all capabilities requested by one plugin together.
/// There is no file, process, environment or
/// gateway capability, and none can be added by a plugin. The one way out of the
/// sandbox is [`Net`](Capability::Net), and only to the hosts the plugin lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Capability {
    /// Read the bytes of the open element, as they are now and as in the original.
    #[serde(rename = "image.read")]
    ImageRead,
    /// Read the map definitions of the open element, and their values.
    #[serde(rename = "maps.read")]
    MapsRead,
    /// Propose byte or map-value edits. The user previews and applies them.
    #[serde(rename = "edits.propose")]
    EditsPropose,
    /// Propose map definitions. Accepted ones land in a pack the plugin owns.
    #[serde(rename = "maps.propose")]
    MapsPropose,
    /// Write lines to the plugin console.
    #[serde(rename = "log")]
    Log,
    /// Read the file being converted (a file or definition a converter service is handed).
    #[serde(rename = "input.read")]
    InputRead,
    /// Connect over HTTPS to the hosts the plugin lists in `hosts`, and to no other (revision 4).
    #[serde(rename = "net")]
    Net,
    /// See this installation's serial number (revision 4).
    #[serde(rename = "install.serial")]
    InstallSerial,
    /// See an identifier of this computer, different for every plugin (revision 4).
    #[serde(rename = "machine.id")]
    MachineId,
}

impl Capability {
    pub const ALL: [Capability; 9] = [
        Capability::ImageRead,
        Capability::MapsRead,
        Capability::EditsPropose,
        Capability::MapsPropose,
        Capability::Log,
        Capability::InputRead,
        Capability::Net,
        Capability::InstallSerial,
        Capability::MachineId,
    ];

    /// The capabilities that came with revision 4.
    pub fn is_revision_4(self) -> bool {
        matches!(self, Capability::Net | Capability::InstallSerial | Capability::MachineId)
    }

    /// The name used in `plugin.toml`.
    pub fn key(self) -> &'static str {
        match self {
            Capability::ImageRead => "image.read",
            Capability::MapsRead => "maps.read",
            Capability::EditsPropose => "edits.propose",
            Capability::MapsPropose => "maps.propose",
            Capability::Log => "log",
            Capability::InputRead => "input.read",
            Capability::Net => "net",
            Capability::InstallSerial => "install.serial",
            Capability::MachineId => "machine.id",
        }
    }

    /// What granting it lets the plugin do, for the approval list.
    pub fn describe(self) -> &'static str {
        match self {
            Capability::ImageRead => "Read the bytes of the open file and of its original",
            Capability::MapsRead => "Read the map definitions of the open file and their values",
            Capability::EditsPropose => "Propose changes to bytes or map values (you preview and apply them)",
            Capability::MapsPropose => "Propose map definitions (you preview them; accepted ones go in the plugin's own pack)",
            Capability::Log => "Write to the plugin console",
            Capability::InputRead => "Read the file being converted",
            Capability::Net => "Connect to the hosts it lists, over HTTPS",
            Capability::InstallSerial => "See this installation's serial number",
            Capability::MachineId => "See an identifier of this computer, different for every plugin",
        }
    }

    pub fn from_key(key: &str) -> Option<Capability> {
        Capability::ALL.into_iter().find(|c| c.key() == key)
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

/// The two extension points of the alpha (SPEC3 EXT-3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A project automation command the user runs.
    #[default]
    Command,
    /// A map detector: returns proposed maps for a plugin-owned pack.
    Detector,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Command => "command",
            Kind::Detector => "map detector",
        }
    }
}

/// A value the user types before a command runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Param {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub default: String,
}

/// One entry point.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    /// Passed to the plugin's `lt_run`.
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub params: Vec<Param>,
    /// For a detector: the name of the map list (pack) its maps go in, such as
    /// "Found maps". Without it the pack is "<plugin name> (plugin)".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack: Option<String>,
}

impl Command {
    /// The name of the pack this detector's maps go in.
    pub fn pack_name(&self, plugin_name: &str) -> String {
        match self.pack.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            Some(p) => p.to_string(),
            None => format!("{plugin_name} (plugin)"),
        }
    }
}

/// An optional editor ribbon tab. It can only reference this plugin's own commands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ribbon {
    pub title: String,
    pub groups: Vec<RibbonGroup>,
}

/// A named group of buttons, in display order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RibbonGroup {
    pub title: String,
    pub commands: Vec<RibbonButton>,
}

/// A shortcut to a declared command. The editor supplies the icon and defaults
/// the label to the command title. Neither changes how the command runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RibbonButton {
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

const MAX_RIBBON_GROUPS: usize = 6;
const MAX_RIBBON_BUTTONS: usize = 6;
const MAX_RIBBON_TEXT: usize = 32;
const RIBBON_ICONS: &[&str] = &["find", "chart", "grid", "edit", "settings", "table", "calculator", "chip", "info", "import", "save"];

impl Ribbon {
    fn validate(&self, manifest: &Manifest) -> Result<(), String> {
        fn check_text(field: &str, text: &str) -> Result<(), String> {
            if text.trim().is_empty() || text.chars().count() > MAX_RIBBON_TEXT || text.chars().any(char::is_control) {
                return Err(format!("plugin.toml: [ribbon] {field} must be a single line of 1 to {MAX_RIBBON_TEXT} characters"));
            }
            Ok(())
        }

        check_text("title", &self.title)?;
        if self.groups.is_empty() || self.groups.len() > MAX_RIBBON_GROUPS {
            return Err(format!("plugin.toml: [ribbon] needs 1 to {MAX_RIBBON_GROUPS} groups"));
        }
        let mut titles = BTreeSet::new();
        let mut commands = BTreeSet::new();
        for group in &self.groups {
            check_text("group title", &group.title)?;
            if !titles.insert(group.title.trim().to_lowercase()) {
                return Err(format!("plugin.toml: [ribbon] group title \"{}\" is used twice", group.title));
            }
            if group.commands.is_empty() || group.commands.len() > MAX_RIBBON_BUTTONS {
                return Err(format!("plugin.toml: [ribbon] group \"{}\" needs 1 to {MAX_RIBBON_BUTTONS} commands", group.title));
            }
            for button in &group.commands {
                let id = button.command.as_str();
                let Some(command) = manifest.command(id) else {
                    return Err(format!("plugin.toml: [ribbon] unknown command \"{id}\". Declare it in [[commands]]."));
                };
                if !commands.insert(id) {
                    return Err(format!("plugin.toml: [ribbon] command \"{id}\" is used twice"));
                }
                check_text(&format!("label for \"{id}\""), button.label.as_deref().unwrap_or(&command.title))?;
                if let Some(icon) = button.icon.as_deref()
                    && !RIBBON_ICONS.contains(&icon)
                {
                    return Err(format!("plugin.toml: [ribbon] unknown icon \"{icon}\". Choose from {}.", RIBBON_ICONS.join(", ")));
                }
            }
        }
        Ok(())
    }
}

/// One service a plugin offers (`[[services]]`, interface 1 revision 3): a
/// typed contract the editor calls by itself. Map detection stays a
/// `[[commands]]` entry of kind `detector`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    /// Unique within the plugin, and not the id of a command.
    pub id: String,
    /// `checksum`, `identify`, `file-convert` or `map-convert`.
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// The contract version of the kind this service speaks (default 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<u32>,
    /// Converters: the file extensions handled, lower case, no dot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    /// Checksum: the ECU, software and layout variants it applies to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<String>,
    /// Checksum: what it covers, in words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub covers: String,
    /// Checksum: bytes its stored value takes (1 to 64).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_bytes: Option<usize>,
    /// Checksum: needs the unmodified stock original.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_original: bool,
    /// Checksum: implements the `correct` op (otherwise the value is written at the storage offset).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub corrects: bool,
}

impl Service {
    /// The kind, once the manifest has been validated.
    pub fn kind(&self) -> ServiceKind {
        ServiceKind::from_key(&self.kind).unwrap_or(ServiceKind::Checksum)
    }

    /// The contract version in use.
    pub fn contract(&self) -> u32 {
        self.contract.unwrap_or(1)
    }

    /// The capabilities this kind of service cannot work without.
    pub fn needs(&self) -> Capability {
        match self.kind() {
            ServiceKind::FileConvert | ServiceKind::MapConvert => Capability::InputRead,
            _ => Capability::ImageRead,
        }
    }
}

/// What a setting is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingKind {
    /// Free text.
    #[default]
    Text,
    /// One of `choices`.
    Choice,
    /// Free text kept in the operating system's credential store, never in a file, and shown masked.
    Secret,
}

/// One value the user gives a plugin (`[[settings]]`, interface 1 revision 4).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    /// Unique among the plugin's settings.
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub kind: SettingKind,
    /// The plugin cannot be used while this is empty.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default: String,
    /// `choice` only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
}

/// The most settings a plugin may declare.
pub const MAX_SETTINGS: usize = 32;
/// The longest a setting's value may be, in bytes.
pub const MAX_SETTING_BYTES: usize = 4096;
/// The most hosts a plugin may list.
pub const MAX_HOSTS: usize = 8;
/// The most fields a sign-in form may have.
pub const MAX_ACCOUNT_FIELDS: usize = 4;

impl Setting {
    /// Check a value against this setting: length, and one of `choices` for a choice.
    pub fn check(&self, value: &str) -> Result<(), String> {
        if value.len() > MAX_SETTING_BYTES {
            return Err(format!("{} is longer than {MAX_SETTING_BYTES} bytes", self.label));
        }
        if value.contains('\0') {
            return Err(format!("{} holds a character that is not allowed", self.label));
        }
        if self.kind == SettingKind::Choice && !value.is_empty() && !self.choices.iter().any(|c| c == value) {
            return Err(format!("{}: \"{value}\" is not one of the choices", self.label));
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        let id = &self.id;
        if self.label.trim().is_empty() || self.label.chars().count() > MAX_TITLE || self.label.chars().any(char::is_control) {
            return Err(format!("plugin.toml: setting \"{id}\" needs a label of 1 to {MAX_TITLE} characters"));
        }
        if self.help.chars().count() > 512 || self.help.chars().any(|c| c.is_control() && c != '\n') {
            return Err(format!("plugin.toml: setting \"{id}\": the help is longer than 512 characters"));
        }
        if self.default.len() > MAX_SETTING_BYTES {
            return Err(format!("plugin.toml: setting \"{id}\": the default is longer than {MAX_SETTING_BYTES} bytes"));
        }
        match self.kind {
            SettingKind::Choice => {
                if self.choices.is_empty()
                    || self.choices.len() > 64
                    || self.choices.iter().any(|c| c.is_empty() || c.chars().count() > MAX_TITLE || c.chars().any(char::is_control))
                {
                    return Err(format!(
                        "plugin.toml: setting \"{id}\" is a choice and needs 1 to 64 choices of 1 to {MAX_TITLE} characters"
                    ));
                }
                if !self.default.is_empty() && !self.choices.contains(&self.default) {
                    return Err(format!("plugin.toml: setting \"{id}\": the default is not one of the choices"));
                }
            }
            SettingKind::Secret => {
                if !self.default.is_empty() {
                    return Err(format!("plugin.toml: setting \"{id}\" is a secret and cannot have a default"));
                }
                if !self.choices.is_empty() {
                    return Err(format!("plugin.toml: setting \"{id}\": only a choice has choices"));
                }
            }
            SettingKind::Text => {
                if !self.choices.is_empty() {
                    return Err(format!("plugin.toml: setting \"{id}\": only a choice has choices"));
                }
            }
        }
        Ok(())
    }
}

/// How the user signs in to a plugin's service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountMode {
    /// The editor shows a form with the declared fields.
    Form,
    /// The plugin sends the user to a page on one of its hosts in the browser.
    Browser,
}

/// One field of a sign-in form.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountField {
    pub id: String,
    pub label: String,
    /// Shown masked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
}

/// `[account]`: the plugin signs the user in to a service (interface 1
/// revision 4). Needs the `net` capability.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    /// The service, as the user knows it: "Example Tuning account".
    pub title: String,
    pub mode: AccountMode,
    /// `form` only: one to four fields.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<AccountField>,
    /// The plugin answers a `status` call (asked at start-up, after sign-in and after a setting changes).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub status: bool,
    /// User-initiated package listing and downloads for a signed-in account (revision 6).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub delivery: bool,
}

/// The reserved id of the account operations in a service call. It is not a
/// valid id for a plugin's own command or service (`$` is not allowed in ids).
pub const ACCOUNT_SERVICE_ID: &str = "$account";

/// A host name a plugin may list in `hosts`: exact DNS names, lower case, ASCII
/// only, at least two labels, no wildcard, no IP address, no `localhost`, no
/// user name, no port.
pub fn check_host(host: &str) -> Result<(), String> {
    let bad = |why: &str| Err(format!("plugin.toml: host \"{host}\" {why}"));
    if host.is_empty() || host.len() > 253 {
        return bad("must be 1 to 253 characters");
    }
    if !host.is_ascii() {
        return bad("must be plain ASCII (internationalised names are not accepted; write the xn-- form)");
    }
    if host != host.to_ascii_lowercase() {
        return bad("must be lower case");
    }
    if host.contains('*') {
        return bad("cannot be a wildcard; list each host");
    }
    if host.contains('@') || host.contains(':') || host.contains('/') || host.contains('[') {
        return bad("must be a bare host name: no user name, port, path or address brackets");
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return bad("must be a full DNS name such as api.example.com (not localhost or a single word)");
    }
    for l in &labels {
        let ok = !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !ok {
            return bad("is not a valid DNS name");
        }
    }
    if labels.last().is_some_and(|l| l.bytes().all(|b| b.is_ascii_digit())) {
        return bad("looks like an IP address; use a DNS name");
    }
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return bad("is a local name; plugins reach public hosts only");
    }
    Ok(())
}

/// The most extensions a converter may list.
const MAX_EXTENSIONS: usize = 16;
/// The longest a title may be.
const MAX_TITLE: usize = 128;

/// The longest pack name a detector may give.
const MAX_PACK_NAME: usize = 64;

/// `plugin.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Stable, unique: letters, digits, `-`, `_` and `.`.
    pub id: String,
    pub name: String,
    pub version: String,
    /// The extension interface version the plugin was built for.
    pub interface: u32,
    /// The module file, beside `plugin.toml`.
    pub wasm: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    /// The capabilities it asks for, by name.
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// The lowest revision of the interface the plugin needs (default 1).
    /// Added in interface 1, revision 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u32>,
    /// The oldest LlandowEditor version the author tested with, as dotted
    /// numbers. Informational: never a reason to refuse by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_editor: Option<String>,
    #[serde(rename = "commands", default)]
    pub commands: Vec<Command>,
    /// Optional shortcuts to declared commands. Added in interface 1, revision 6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ribbon: Option<Ribbon>,
    /// Services the editor calls by itself. Added in interface 1, revision 3.
    #[serde(rename = "services", default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<Service>,
    /// What the user fills in for the plugin. Added in interface 1, revision 4.
    #[serde(rename = "settings", default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<Setting>,
    /// The hosts the plugin may connect to with the `net` capability. Added in interface 1, revision 4.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    /// How the user signs in to the plugin's service. Added in interface 1, revision 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<Account>,
    /// Editor-managed connection ID. Such packages cannot supply their own operations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest, String> {
        let m: Manifest = toml::from_str(text).map_err(|e| format!("plugin.toml: {}", e.message()))?;
        m.validate()?;
        Ok(m)
    }

    fn validate(&self) -> Result<(), String> {
        if !is_safe_id(&self.id) {
            return Err(format!("plugin.toml: \"{}\" is not a valid plugin id (letters, digits, '-', '_' and '.')", self.id));
        }
        if self.name.trim().is_empty() {
            return Err("plugin.toml: the name is empty".into());
        }
        // One plain file name beside plugin.toml: no folder, drive or stream
        // name, no device name (`NUL.wasm`), nothing Windows reads as a path.
        if le_core::project::check_file_name(&self.wasm).is_err() || self.wasm.starts_with('.') || !self.wasm.ends_with(".wasm") {
            return Err(format!("plugin.toml: \"{}\" must be a .wasm file beside plugin.toml", self.wasm));
        }
        for c in &self.capabilities {
            if Capability::from_key(c).is_none() {
                let known = Capability::ALL.iter().map(|c| c.key()).collect::<Vec<_>>().join(", ");
                return Err(format!(
                    "plugin.toml: there is no capability \"{c}\" (the capabilities are {known}; there is no file, process or gateway access)"
                ));
            }
        }
        if let Some(connection) = &self.connection {
            if connection != &self.id {
                return Err("plugin.toml: connection must equal the plugin id".into());
            }
            if self.name.strip_prefix("extension ").is_none_or(|s| s.trim().is_empty() || s.chars().any(char::is_control)) {
                return Err("plugin.toml: a connection name must start with \"extension \" followed by its name".into());
            }
            if !self.capabilities.is_empty()
                || !self.hosts.is_empty()
                || !self.commands.is_empty()
                || !self.services.is_empty()
                || !self.settings.is_empty()
                || self.account.is_some()
                || self.ribbon.is_some()
            {
                return Err("plugin.toml: an editor-managed connection cannot declare capabilities, hosts, commands, services, settings, an account or a ribbon".into());
            }
        } else if self.commands.is_empty() && self.services.is_empty() && !self.account.as_ref().is_some_and(|a| a.delivery) {
            return Err("plugin.toml: no [[commands]] and no [[services]]".into());
        }
        if self.revision == Some(0) {
            return Err("plugin.toml: revision starts at 1".into());
        }
        if let Some(v) = &self.min_editor
            && !is_dotted_number(v)
        {
            return Err(format!("plugin.toml: min_editor \"{v}\" is not a version of dotted numbers such as \"0.0.1\""));
        }
        let mut ids = BTreeSet::new();
        for c in &self.commands {
            if !is_safe_id(&c.id) || !ids.insert(c.id.as_str()) {
                return Err(format!("plugin.toml: command id \"{}\" is invalid or used twice", c.id));
            }
            if let Some(p) = &c.pack {
                if c.kind != Kind::Detector {
                    return Err(format!("plugin.toml: command \"{}\" names a pack, which only a detector can", c.id));
                }
                let p = p.trim();
                if p.is_empty() || p.chars().count() > MAX_PACK_NAME || p.chars().any(char::is_control) {
                    return Err(format!("plugin.toml: command \"{}\": the pack name must be 1 to {MAX_PACK_NAME} characters", c.id));
                }
            }
        }
        // Once, not once a service: a damaged manifest can hold thousands of each.
        let requested = self.requested();
        for s in &self.services {
            if !is_safe_id(&s.id) || !ids.insert(s.id.as_str()) {
                return Err(format!(
                    "plugin.toml: service id \"{}\" is invalid or used twice (service and command ids share one list)",
                    s.id
                ));
            }
            s.validate()?;
            if !requested.contains(&s.needs()) {
                return Err(format!(
                    "plugin.toml: service \"{}\" ({}) cannot work without \"{}\"; add it to capabilities",
                    s.id,
                    s.kind,
                    s.needs()
                ));
            }
        }
        if let Some(ribbon) = &self.ribbon {
            ribbon.validate(self)?;
        }
        self.validate_revision_4()
    }

    fn validate_revision_4(&self) -> Result<(), String> {
        let net = self.requested().contains(&Capability::Net);
        if net && self.hosts.is_empty() {
            return Err("plugin.toml: \"net\" is asked for but no hosts are listed (hosts = [\"api.example.com\"])".into());
        }
        if !net && !self.hosts.is_empty() {
            return Err("plugin.toml: hosts are listed but \"net\" is not in capabilities".into());
        }
        if self.hosts.len() > MAX_HOSTS {
            return Err(format!("plugin.toml: at most {MAX_HOSTS} hosts may be listed, not {}", self.hosts.len()));
        }
        let mut seen = BTreeSet::new();
        for h in &self.hosts {
            check_host(h)?;
            if !seen.insert(h.as_str()) {
                return Err(format!("plugin.toml: host \"{h}\" is listed twice"));
            }
        }
        if self.settings.len() > MAX_SETTINGS {
            return Err(format!("plugin.toml: at most {MAX_SETTINGS} settings may be declared, not {}", self.settings.len()));
        }
        let mut ids = BTreeSet::new();
        for s in &self.settings {
            if !is_safe_id(&s.id) || !ids.insert(s.id.as_str()) {
                return Err(format!("plugin.toml: setting id \"{}\" is invalid or used twice", s.id));
            }
            s.validate()?;
        }
        if let Some(a) = &self.account {
            if !net {
                return Err("plugin.toml: [account] needs the \"net\" capability".into());
            }
            if a.title.trim().is_empty() || a.title.chars().count() > MAX_TITLE || a.title.chars().any(char::is_control) {
                return Err(format!("plugin.toml: [account] needs a title of 1 to {MAX_TITLE} characters"));
            }
            match a.mode {
                AccountMode::Form => {
                    if a.fields.is_empty() || a.fields.len() > MAX_ACCOUNT_FIELDS {
                        return Err(format!("plugin.toml: a form sign-in needs 1 to {MAX_ACCOUNT_FIELDS} fields, not {}", a.fields.len()));
                    }
                    let mut ids = BTreeSet::new();
                    for f in &a.fields {
                        if !is_safe_id(&f.id) || !ids.insert(f.id.as_str()) {
                            return Err(format!("plugin.toml: sign-in field id \"{}\" is invalid or used twice", f.id));
                        }
                        if f.label.trim().is_empty() || f.label.chars().count() > MAX_TITLE || f.label.chars().any(char::is_control) {
                            return Err(format!("plugin.toml: sign-in field \"{}\" needs a label of 1 to {MAX_TITLE} characters", f.id));
                        }
                    }
                }
                AccountMode::Browser => {
                    if !a.fields.is_empty() {
                        return Err("plugin.toml: a browser sign-in has no fields".into());
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether the manifest uses anything that arrived with revision 4.
    pub fn uses_revision_4(&self) -> bool {
        !self.settings.is_empty() || !self.hosts.is_empty() || self.account.is_some() || self.requested().iter().any(|c| c.is_revision_4())
    }

    /// The lowest revision of the interface this plugin needs: what it says,
    /// raised to the minimum needed for the features the manifest declares.
    pub fn required_revision(&self) -> u32 {
        let implied = if self.ribbon.is_some() || self.connection.is_some() || self.account.as_ref().is_some_and(|a| a.delivery) {
            6
        } else if self.uses_revision_4() {
            4
        } else if !self.services.is_empty() || self.requested().contains(&Capability::InputRead) {
            3
        } else {
            1
        };
        self.revision.unwrap_or(1).max(implied)
    }

    /// The service the plugin signs the user in to, if it does.
    pub fn account_title(&self) -> Option<&str> {
        self.account.as_ref().map(|a| a.title.as_str())
    }

    pub fn setting(&self, id: &str) -> Option<&Setting> {
        self.settings.iter().find(|s| s.id == id)
    }

    pub fn service(&self, id: &str) -> Option<&Service> {
        self.services.iter().find(|s| s.id == id)
    }

    /// The capabilities asked for.
    pub fn requested(&self) -> BTreeSet<Capability> {
        self.capabilities.iter().filter_map(|c| Capability::from_key(c)).collect()
    }

    pub fn command(&self, id: &str) -> Option<&Command> {
        self.commands.iter().find(|c| c.id == id)
    }
}

impl Service {
    fn validate(&self) -> Result<(), String> {
        let id = &self.id;
        let Some(kind) = ServiceKind::from_key(&self.kind) else {
            return Err(format!(
                "plugin.toml: service \"{id}\" has kind \"{}\", which this LlandowEditor does not know (it knows checksum, identify, file-convert and map-convert). A newer LlandowEditor may be needed.",
                self.kind
            ));
        };
        if kind == ServiceKind::Detect {
            return Err(format!(
                "plugin.toml: service \"{id}\": map detection is a [[commands]] entry of kind \"detector\", not a service"
            ));
        }
        if self.title.trim().is_empty() || self.title.chars().count() > MAX_TITLE || self.title.chars().any(char::is_control) {
            return Err(format!("plugin.toml: service \"{id}\" needs a title of 1 to {MAX_TITLE} characters"));
        }
        if self.contract == Some(0) {
            return Err(format!("plugin.toml: service \"{id}\": contract starts at 1"));
        }
        let converter = matches!(kind, ServiceKind::FileConvert | ServiceKind::MapConvert);
        if converter {
            if self.extensions.is_empty() || self.extensions.len() > MAX_EXTENSIONS {
                return Err(format!(
                    "plugin.toml: service \"{id}\" lists 1 to {MAX_EXTENSIONS} extensions (extensions = [\"hex\"]), not {}",
                    self.extensions.len()
                ));
            }
            for e in &self.extensions {
                if e.is_empty() || e.len() > 16 || !e.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) {
                    return Err(format!(
                        "plugin.toml: service \"{id}\": extension \"{e}\" must be 1 to 16 lower-case letters or digits, without a dot"
                    ));
                }
            }
        } else if !self.extensions.is_empty() {
            return Err(format!("plugin.toml: service \"{id}\": only a converter lists extensions"));
        }
        if kind == ServiceKind::Checksum {
            match self.storage_bytes {
                Some(1..=64) => {}
                _ => return Err(format!("plugin.toml: service \"{id}\" needs storage_bytes from 1 to 64 (the bytes its value takes)")),
            }
        } else if self.storage_bytes.is_some()
            || !self.variants.is_empty()
            || !self.covers.is_empty()
            || self.needs_original
            || self.corrects
        {
            return Err(format!(
                "plugin.toml: service \"{id}\": variants, covers, storage_bytes, needs_original and corrects belong to a checksum service"
            ));
        }
        Ok(())
    }
}

/// "0.0.1": numbers separated by dots.
fn is_dotted_number(v: &str) -> bool {
    !v.is_empty() && v.split('.').all(|p| !p.is_empty() && p.len() <= 9 && p.chars().all(|c| c.is_ascii_digit()))
}

pub fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('.')
        && !id.ends_with('.')
        && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !le_core::project::is_reserved_device_name(id)
}

#[cfg(test)]
mod tests;
