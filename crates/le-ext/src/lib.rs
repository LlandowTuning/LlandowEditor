//! The plugin host (SPEC3 EXT-1, EXT-2, EXT-3, EXT-7, EXT-8; Appendix B).
//!
//! Users write plugins as WebAssembly modules (in Rust with `le-ext-sdk`, or
//! anything that builds a core module). The host runs them on wasmtime with:
//!
//! - **Deny-by-default capabilities.** A plugin asks for capabilities in its
//!   `plugin.toml`. The user accepts all permissions for this exact plugin
//!   or leaves it disabled. A call to a host function
//!   whose capability is not granted stops the plugin with a clear message.
//!   There is no file, process, environment or gateway capability, and no
//!   WASI is linked at all. The only way out is the `net` capability (revision 4):
//!   HTTPS to the hosts the plugin lists and the user accepted, through
//!   [`net`], and nowhere else.
//! - **Limits per call:** memory, wall-clock time and fuel, plus a cap on what
//!   a call can hand back. Hitting any of them stops that call, not the app.
//! - **Propose-only writes.** A plugin never writes. It hands back byte or
//!   map-value edits, which become one [`le_core::edit::Proposal`] the user
//!   previews and applies as one undo step, and map definitions, which go into
//!   a pack the plugin owns once the user accepts them.
//! - **Trust pinned to the files.** A grant records the hash of `plugin.toml`
//!   and the `.wasm`; any change (a new host included) asks for the grant again
//!   ([`trust`]). Nothing of a plugin runs before it is granted: compiling a
//!   module to check it ([`Host::load`]) runs none of its code.
//! - **Lock.** While the editor is locked nothing starts, nothing is sent and a
//!   running call is stopped (EXT-7, AUTH-22). No host function can read
//!   the editor's credentials. A plugin's own settings and
//!   sign-in session are kept in the operating system's credential store
//!   ([`secrets`]) and are given back to that plugin only.
//!
//! The interface a plugin is built against is versioned:
//! [`INTERFACE_VERSION`] (the same number as
//! [`le_core::edit::EXTENSION_INTERFACE_VERSION`]) and the import module
//! [`IMPORT_MODULE`]. A plugin built for another version is refused before it
//! runs. The interface itself is documented in `docs/PLUGINS.md`; what this
//! editor will do with a given plugin is decided by [`compat`].

pub mod account;
pub mod compat;
pub mod env;
pub mod examples;
pub mod host;
pub mod identity;
pub mod manifest;
pub mod net;
pub mod package;
pub mod proposals;
pub mod secrets;
pub mod services;
pub mod trust;

pub use compat::Compatibility;
pub use env::{Env, Environment, Session};
pub use host::{
    Ecu, HOST_FUNCTIONS, Host, Limits, Loaded, MapInfo, MapRef, NewAxis, NewMap, RunError, RunInput, RunOutput, ServiceAnswer, ServiceCall,
};
pub use identity::Identity;
pub use manifest::{
    Account, AccountField, AccountMode, Capability, Command, Kind, Manifest, Param, Ribbon, RibbonButton, RibbonGroup, Service, Setting,
    SettingKind,
};
pub use trust::{Found, Grant, Grants, Status};

/// The extension interface this host provides.
pub const INTERFACE_VERSION: u32 = le_core::edit::EXTENSION_INTERFACE_VERSION;

/// The module name plugins import host functions from. It carries the
/// interface version, so a module built for another version cannot link.
pub const IMPORT_MODULE: &str = "lt_ext_v1";

/// The revision of interface 1 this host provides. Revisions only add: a plugin
/// built for revision N keeps working on every later revision. Revision 2 added
/// the ECU details and map axes; revision 3 added services (and `input.read`);
/// revision 4 added settings, network access to declared hosts, sign-in,
/// the install serial number and a machine identifier. Revision 5 added
/// reversed stored rows to map proposals. Revision 6 added optional ribbon
/// shortcuts, account delivery and managed connections. Revision 7 added an
/// optional confidence to map proposals.
/// Passed to every plugin in the context as `revision`.
pub const INTERFACE_REVISION: u32 = 7;

const _: () = assert!(INTERFACE_VERSION == 1, "IMPORT_MODULE must name the interface version");

/// The user's plugins folder when the settings name none: `plugins` in the
/// per-user configuration folder.
pub fn default_plugins_dir(config_dir: &std::path::Path) -> std::path::PathBuf {
    config_dir.join("plugins")
}

/// The ids, versions and hashes of loaded plugins, for the gateway session
/// attestation (SPEC3 Appendix B), so the server can see the client is
/// extended. A plugin's own network access is only what it lists and the user accepted.
pub fn attestation(loaded: &[Loaded]) -> Vec<(String, String, String)> {
    loaded.iter().map(|l| (l.manifest.id.clone(), l.manifest.version.clone(), l.hash.clone())).collect()
}
