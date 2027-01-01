//! What the editor asks of an account extension.
//!
//! An extension supplies sign-in and launch checks through [`Extension`].
//! The editor calls it from the UI thread once per frame in this order.
//! [`begin_frame`](Extension::begin_frame), then
//! [`covers`](Extension::covers) (and, while it is true,
//! [`show_cover`](Extension::show_cover) instead of any project content), and
//! [`online`](Extension::online) wherever online work may start. With no
//! extension these account actions are unavailable.
//!
//! An extension reaches the editor through an [`ExtensionFactory`], which the
//! program that embeds the editor hands to it at start-up. The editor starts
//! the factory (unless the user has blocked that extension) and keeps the
//! [`Extension`] it returns for the whole run.

use std::sync::Arc;

use crate::Services;
use crate::detect::MapDetector;
use crate::provide::{ProviderState, ServiceRegistry};

/// An account extension, as the editor's first window sees it. Secondary
/// windows have no extension of their own: they are hidden while the first
/// window's extension covers.
pub trait Extension {
    /// The displayed name begins with "extension", for example "extension Example".
    fn name(&self) -> &str;

    /// Called once at the start of every frame of the first window, before
    /// anything else here. The extension reads its state once, so that
    /// [`covers`](Extension::covers) and [`online`](Extension::online) give
    /// the same answer for the whole frame, and does its per-frame upkeep
    /// (for instance clearing a finished sign-in form).
    fn begin_frame(&mut self);

    /// True while the editor's content must stay hidden: not signed in, locked,
    /// checking. While true the editor draws no project content, handles no
    /// project input and keeps its plugins locked.
    fn covers(&self) -> bool;

    /// Draw the full-window cover (sign-in, registration, locked, ...) and
    /// handle its input. Called each frame while [`covers`](Extension::covers)
    /// is true, after the editor has drawn its title bar. It takes the frame's
    /// `Ui` because the cover is a panel drawn inside it.
    fn show_cover(&mut self, ui: &mut egui::Ui);

    /// True while online calls can succeed right now (the session is open).
    /// Queued work is sent only while this is true.
    fn online(&self) -> bool;

    /// The handle for online calls. The same handle for the extension's whole
    /// life; calls through it fail cleanly while not [`online`](Extension::online).
    fn services(&self) -> Services;

    /// Small status-bar additions (a reconnecting countdown, a newer-build
    /// note). Called inside the status bar's horizontal row, before the
    /// editor's own items; draw nothing when there is nothing to say.
    fn status_bar(&mut self, ui: &mut egui::Ui);

    /// One line for the About window about this machine's standing, such as
    /// "Authorised by the launch check". `None` to show nothing.
    fn about_line(&self) -> Option<String>;

    /// A map detector the editor may run on the open file (the map list's
    /// "Detect maps"). It works on this machine and needs no session. Only
    /// reachable while the extension runs and does not [`cover`](Extension::covers)
    /// the editor. Default: none, and the editor then offers no such button.
    fn map_detector(&self) -> Option<Arc<dyn MapDetector>> {
        None
    }

    /// Add the services this extension offers (checksum methods, identifiers,
    /// converters, detectors) to the registry. Called once after
    /// [`ExtensionFactory::start`]; the editor calls the services off the UI
    /// thread. A [`map_detector`](Extension::map_detector) that is not added
    /// here is added by the editor. Default: nothing.
    fn provide(&self, registry: &mut ServiceRegistry) {
        let _ = registry;
    }

    /// Whether the extension can be used right now. Asked on the UI thread.
    /// The default: [`NeedsSignIn`](ProviderState::NeedsSignIn) while it
    /// [`covers`](Extension::covers) the editor, otherwise ready.
    fn state(&self) -> ProviderState {
        if self.covers() {
            ProviderState::NeedsSignIn { message: format!("{}: sign in to use this", self.name()) }
        } else {
            ProviderState::Ready
        }
    }

    /// Draw the extension's sign-in or configuration panel inside the Plugins
    /// window. Returns whether it drew anything. Default: nothing.
    fn show_account(&mut self, ui: &mut egui::Ui) -> bool {
        let _ = ui;
        false
    }
}

/// What kind of thing an extension does that the user has to accept before it
/// starts. Each kind has a fixed description in plain words
/// ([`describe`](UseKind::describe)); [`ExtensionUse::detail`] adds the specifics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UseKind {
    /// It connects to the internet.
    Network,
    /// It signs you in to an online service.
    SignIn,
    /// It hides the editor until you are signed in or authorised.
    CoversEditor,
    /// It reads this installation's serial number.
    InstallSerial,
    /// It reads an identifier of this computer.
    MachineIdent,
    /// It keeps secrets in the operating system's credential store.
    CredentialStore,
    /// It offers services the editor calls by itself.
    Provides,
    /// Anything else; the detail says what.
    Other,
}

impl UseKind {
    /// A stable name, used when the declared uses are hashed.
    pub fn key(self) -> &'static str {
        match self {
            UseKind::Network => "network",
            UseKind::SignIn => "sign-in",
            UseKind::CoversEditor => "covers-editor",
            UseKind::InstallSerial => "install-serial",
            UseKind::MachineIdent => "machine-ident",
            UseKind::CredentialStore => "credential-store",
            UseKind::Provides => "provides",
            UseKind::Other => "other",
        }
    }

    /// What it means, in plain words.
    pub fn describe(self) -> &'static str {
        match self {
            UseKind::Network => "Connects to the internet",
            UseKind::SignIn => "Signs you in to an online service",
            UseKind::CoversEditor => "Hides the editor until you are signed in or authorised",
            UseKind::InstallSerial => "Reads this installation's serial number",
            UseKind::MachineIdent => "Reads an identifier of this computer",
            UseKind::CredentialStore => "Keeps secrets in your operating system's credential store",
            UseKind::Provides => "Offers services the editor calls by itself, without asking each time",
            UseKind::Other => "Does something else, described below",
        }
    }
}

/// One thing an extension does that the user accepts before it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtensionUse {
    pub kind: UseKind,
    /// The specifics: which hosts or service, what for. Shown after the description.
    pub detail: &'static str,
}

/// What an extension is, for the editor's Plugins window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtensionInfo {
    /// A stable identifier, e.g. "example-account". The user's block list is keyed by it.
    pub id: &'static str,
    /// The displayed name begins with "extension", for example "extension Example".
    pub name: &'static str,
    pub version: &'static str,
    pub publisher: &'static str,
    /// One sentence on what the extension does.
    pub description: &'static str,
    /// Everything it does that the user has to accept before it is started.
    /// The editor starts the extension only once the user has accepted exactly
    /// this list; a changed list asks again. An extension must not do
    /// something it does not declare here.
    pub uses: &'static [ExtensionUse],
}

impl ExtensionInfo {
    /// A SHA-256 (hex) of the declared uses, kept with the user's acceptance:
    /// when it changes the user is asked again.
    pub fn uses_hash(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(b"llandoweditor-extension-uses-v1\0");
        for u in self.uses {
            h.update(u.kind.key().as_bytes());
            h.update([0]);
            h.update((u.detail.len() as u64).to_le_bytes());
            h.update(u.detail.as_bytes());
            h.update([0]);
        }
        le_core::project::fsio::hex(&h.finalize())
    }
}

/// What the editor tells an extension when it starts it.
pub struct HostContext<'a> {
    /// The first window's egui context: for waking the UI from a worker
    /// thread (`request_repaint`) and for opening the web browser (`open_url`).
    pub egui: &'a egui::Context,
    /// The editor's per-user settings folder, if there is one.
    pub config_dir: Option<std::path::PathBuf>,
    /// The editor build (the version of the app) the extension reports to its services.
    pub client_build: &'a str,
    /// The command-line options this extension declared in
    /// [`options`](ExtensionFactory::options), as (flag, value), in the order given.
    pub options: &'a [(String, String)],
    /// This installation's serial number: given only when the extension
    /// declared [`UseKind::InstallSerial`] and the user accepted it.
    pub install_serial: Option<String>,
    /// An identifier of this computer, different for every extension and
    /// derived from its id: given only when the extension declared
    /// [`UseKind::MachineIdent`] and the user accepted it.
    pub machine_ident: Option<String>,
}

/// Presentation of an extension's saved map packs. This is available before
/// sign-in and never grants a detector permission to read a project or run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapProvider {
    /// Stable extension ID. Pack ownership stays with individual detectors.
    pub id: &'static str,
    pub title: &'static str,
    /// Detector that supplies confirmed maps, potential maps and diagnostics.
    pub identification: Option<&'static str>,
    /// Other detectors contributing a named pack to the same tree.
    pub detectors: &'static [(&'static str, &'static str)],
}

/// How an extension is offered to the editor. Created by the program that
/// embeds the editor, before any window exists.
pub trait ExtensionFactory {
    fn info(&self) -> ExtensionInfo;

    /// A trusted factory linked into the host can select its own signed
    /// release edition. The default leaves the host's edition unchanged.
    fn update_edition(&self) -> Option<&'static str> {
        None
    }

    /// Group saved detector packs in the Maps pane, even while offline.
    fn map_provider(&self) -> Option<MapProvider> {
        None
    }

    /// Optional manifest for a bundled, removable managed connection.
    /// The host must match the exact package before offering this factory.
    fn connection_manifest(&self) -> Option<&'static str> {
        None
    }

    /// Command-line flags (each takes one value) the editor should accept and
    /// pass through in [`HostContext::options`], e.g. `["--example-profile"]`.
    /// The editor knows no extension's flags itself. Default: none.
    fn options(&self) -> &'static [&'static str] {
        &[]
    }

    /// Start the extension. Called once, on the UI thread, when the first
    /// window is created and the extension is not blocked. An `Err` is shown
    /// to the user and the editor then runs without this extension.
    fn start(&self, host: &HostContext<'_>) -> Result<Box<dyn Extension>, String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Plain {
        covers: bool,
    }

    impl Extension for Plain {
        fn name(&self) -> &str {
            "Plain"
        }
        fn begin_frame(&mut self) {}
        fn covers(&self) -> bool {
            self.covers
        }
        fn show_cover(&mut self, _ui: &mut egui::Ui) {}
        fn online(&self) -> bool {
            false
        }
        fn services(&self) -> Services {
            unreachable!("not used")
        }
        fn status_bar(&mut self, _ui: &mut egui::Ui) {}
        fn about_line(&self) -> Option<String> {
            None
        }
    }

    #[test]
    fn an_extension_needs_sign_in_while_it_covers_the_editor_and_is_ready_otherwise() {
        assert_eq!(Plain { covers: false }.state(), ProviderState::Ready);
        assert_eq!(Plain { covers: true }.state(), ProviderState::NeedsSignIn { message: "Plain: sign in to use this".into() });
    }

    #[test]
    fn the_uses_hash_changes_with_any_declared_use() {
        let one = ExtensionUse { kind: UseKind::Network, detail: "a.example" };
        let info =
            |uses: &'static [ExtensionUse]| ExtensionInfo { id: "x", name: "X", version: "1", publisher: "P", description: "D", uses };
        let base = info(Box::leak(Box::new([one]))).uses_hash();
        assert_eq!(base, info(Box::leak(Box::new([one]))).uses_hash(), "stable");
        assert_ne!(base, info(Box::leak(Box::new([ExtensionUse { kind: UseKind::Network, detail: "b.example" }]))).uses_hash());
        assert_ne!(base, info(Box::leak(Box::new([ExtensionUse { kind: UseKind::SignIn, detail: "a.example" }]))).uses_hash());
        assert_ne!(base, info(Box::leak(Box::new([one, ExtensionUse { kind: UseKind::Other, detail: "" }]))).uses_hash());
        assert_ne!(base, info(&[]).uses_hash());
        for k in [
            UseKind::Network,
            UseKind::SignIn,
            UseKind::CoversEditor,
            UseKind::InstallSerial,
            UseKind::MachineIdent,
            UseKind::CredentialStore,
            UseKind::Provides,
            UseKind::Other,
        ] {
            assert!(!k.describe().is_empty() && !k.key().is_empty());
        }
    }
}
