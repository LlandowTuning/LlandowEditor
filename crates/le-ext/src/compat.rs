//! What this editor will do with a plugin, decided before anything runs.
//!
//! Three numbers, each with one meaning:
//!
//! - the **interface** (the breaking generation, today 1): the import module
//!   name (`lt_ext_v1`) carries it, and a plugin is never run against a
//!   different one;
//! - the **revision** within an interface: additive only. A plugin names the
//!   lowest revision it needs (`revision` in `plugin.toml`, default 1); the
//!   editor serves every revision up to its own;
//! - the **contract** of a service kind: the version of that kind's ops, args
//!   and answers, so one kind can change without touching the others.
//!
//! What the host supports is data ([`SUPPORTED`]), not scattered checks.
//! [`plugin`] and [`service`] turn a manifest into a [`Compatibility`], and
//! both the loader and the user interface use them. A second interface would
//! be one more entry in the table and one more linker.

use le_services::ServiceKind;

use crate::manifest::{Capability, Manifest, Service};

/// What one interface of the extension API is and how far this editor serves it.
#[derive(Debug)]
pub struct InterfaceSupport {
    pub interface: u32,
    /// The import module its host functions live in.
    pub import_module: &'static str,
    /// The highest revision this editor provides.
    pub max_revision: u32,
    /// Per service kind, the contract versions served: `(kind, lowest, highest)`.
    pub contracts: &'static [(ServiceKind, u32, u32)],
    /// Every host function of the interface, with the capability it needs
    /// (`None`: always allowed).
    pub functions: &'static [(&'static str, Option<Capability>)],
}

/// The interfaces this editor serves. Only interface 1 exists.
pub const SUPPORTED: [InterfaceSupport; 1] = [InterfaceSupport {
    interface: 1,
    import_module: crate::IMPORT_MODULE,
    max_revision: crate::INTERFACE_REVISION,
    contracts: &[
        (ServiceKind::Checksum, 1, 1),
        (ServiceKind::Identify, 1, 1),
        (ServiceKind::FileConvert, 1, 1),
        (ServiceKind::MapConvert, 1, 1),
        (ServiceKind::Detect, 1, 1),
    ],
    functions: &crate::host::HOST_FUNCTIONS,
}];

/// The entry for `interface`, if this editor serves it.
pub fn support(interface: u32) -> Option<&'static InterfaceSupport> {
    SUPPORTED.iter().find(|s| s.interface == interface)
}

/// The verdict on a plugin or one of its services.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Compatibility {
    /// Built for exactly what this editor provides.
    Ok,
    /// Built for an older revision or contract that this editor still serves.
    OkOlder { note: String },
    /// Needs more than this editor provides: it does not run.
    NeedsNewerEditor { what: String },
    /// Built for an interface or contract this editor no longer serves.
    Retired { what: String },
    /// The manifest contradicts itself.
    Invalid { why: String },
}

impl Compatibility {
    /// It may run (or be registered).
    pub fn is_runnable(&self) -> bool {
        matches!(self, Compatibility::Ok | Compatibility::OkOlder { .. })
    }

    /// The sentence to show, if there is one to say.
    pub fn message(&self) -> Option<&str> {
        match self {
            Compatibility::Ok => None,
            Compatibility::OkOlder { note } => Some(note),
            Compatibility::NeedsNewerEditor { what } | Compatibility::Retired { what } => Some(what),
            Compatibility::Invalid { why } => Some(why),
        }
    }

    /// The reason it cannot run, or `Ok(())`.
    pub fn runnable(&self) -> Result<(), String> {
        if self.is_runnable() { Ok(()) } else { Err(self.message().unwrap_or("").to_string()) }
    }
}

/// The text for a plugin built for another interface than any this editor serves.
pub fn interface_message(theirs: u32) -> String {
    let mine = SUPPORTED.iter().map(|s| s.interface.to_string()).collect::<Vec<_>>().join(" and ");
    let newest = SUPPORTED.last().map_or(1, |s| s.interface);
    format!(
        "it was built for extension interface {theirs}, and this LlandowEditor provides interface {mine}. It is never run against a different interface; get a build of the plugin for interface {newest}."
    )
}

/// The verdict on a whole plugin: interface and revision.
pub fn plugin(m: &Manifest) -> Compatibility {
    let Some(s) = support(m.interface) else {
        let newest = SUPPORTED.iter().map(|s| s.interface).max().unwrap_or(1);
        return if m.interface > newest {
            Compatibility::NeedsNewerEditor { what: interface_message(m.interface) }
        } else {
            Compatibility::Retired { what: interface_message(m.interface) }
        };
    };
    revision(m, s)
}

fn revision(m: &Manifest, s: &InterfaceSupport) -> Compatibility {
    let needs = m.required_revision();
    if needs > s.max_revision {
        return Compatibility::NeedsNewerEditor {
            what: format!(
                "it needs revision {needs} of extension interface {}, and this LlandowEditor provides revision {}. Get a newer LlandowEditor, or a build of the plugin for revision {} or lower.",
                s.interface, s.max_revision, s.max_revision
            ),
        };
    }
    if needs < s.max_revision {
        return Compatibility::OkOlder {
            note: format!(
                "built for revision {needs} of extension interface {}; this LlandowEditor provides revision {}, which still serves it.",
                s.interface, s.max_revision
            ),
        };
    }
    Compatibility::Ok
}

/// The verdict on one service of a plugin: the plugin's own, then the contract of its kind.
pub fn service(m: &Manifest, svc: &Service) -> Compatibility {
    let whole = plugin(m);
    if !whole.is_runnable() {
        return whole;
    }
    let Some(s) = support(m.interface) else { return whole };
    let kind = svc.kind();
    let (lo, hi) = s.contracts.iter().find(|(k, ..)| *k == kind).map_or((1, 1), |&(_, lo, hi)| (lo, hi));
    let served = if lo == hi { format!("{lo}") } else { format!("{lo} to {hi}") };
    let contract = svc.contract();
    if contract > hi {
        Compatibility::NeedsNewerEditor {
            what: format!(
                "\"{}\" speaks {} contract {contract}, and this LlandowEditor serves {served}. Get a newer LlandowEditor, or a build of the plugin for contract {hi}.",
                svc.id,
                kind.key()
            ),
        }
    } else if contract < lo {
        Compatibility::Retired {
            what: format!(
                "\"{}\" speaks {} contract {contract}, which this LlandowEditor no longer serves (it serves {served}). Get a newer build of the plugin.",
                svc.id,
                kind.key()
            ),
        }
    } else if contract < hi {
        Compatibility::OkOlder {
            note: format!("\"{}\" speaks {} contract {contract}; this LlandowEditor serves {served}.", svc.id, kind.key()),
        }
    } else {
        whole
    }
}

/// A note when the plugin's author tested with a newer editor than this one
/// (`min_editor`). Only a note: it never stops a plugin.
pub fn editor_note(m: &Manifest, editor_version: &str) -> Option<String> {
    let wanted = m.min_editor.as_deref()?;
    let parse = |v: &str| v.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (mut a, mut b) = (parse(wanted), parse(editor_version));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    (b < a).then(|| format!("the author tested with LlandowEditor {wanted} or newer; this is {editor_version}. It may still work."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(extra: &str) -> Manifest {
        Manifest::parse(&format!("id = \"p\"\nname = \"P\"\nversion = \"1\"\ninterface = 1\nwasm = \"p.wasm\"\n{extra}\n[[commands]]\nid = \"go\"\ntitle = \"Go\"\n")).unwrap()
    }

    #[test]
    fn the_table_serves_interface_one_up_to_the_current_revision() {
        assert_eq!(SUPPORTED.len(), 1);
        let s = support(1).unwrap();
        assert_eq!((s.import_module, s.max_revision), ("lt_ext_v1", crate::INTERFACE_REVISION));
        assert!(support(2).is_none());
        for k in ServiceKind::ALL {
            assert!(s.contracts.iter().any(|(kind, lo, hi)| *kind == k && (*lo, *hi) == (1, 1)), "{k:?}");
        }
    }

    #[test]
    fn an_old_manifest_with_no_revision_still_runs() {
        let v = plugin(&manifest(""));
        assert!(v.is_runnable(), "{v:?}");
        assert!(matches!(v, Compatibility::OkOlder { .. }), "an older revision is still served");
    }

    #[test]
    fn revisions_up_to_the_hosts_run_and_higher_ones_do_not() {
        for v in 1..crate::INTERFACE_REVISION {
            assert!(matches!(plugin(&manifest(&format!("revision = {v}"))), Compatibility::OkOlder { .. }));
        }
        assert_eq!(plugin(&manifest(&format!("revision = {}", crate::INTERFACE_REVISION))), Compatibility::Ok);
        let v = plugin(&manifest("revision = 99"));
        let Compatibility::NeedsNewerEditor { what } = &v else { panic!("{v:?}") };
        assert!(what.contains("revision 99") && what.contains("provides revision 7") && what.contains("newer LlandowEditor"), "{what}");
        assert!(!v.is_runnable());
    }

    #[test]
    fn another_interface_is_refused_in_both_directions_with_the_existing_wording() {
        let mut m = manifest("");
        m.interface = 2;
        let Compatibility::NeedsNewerEditor { what } = plugin(&m) else { panic!() };
        assert!(
            what.contains("built for extension interface 2")
                && what.contains("provides interface 1")
                && what.contains("never run against a different interface"),
            "{what}"
        );
        m.interface = 0;
        assert!(matches!(plugin(&m), Compatibility::Retired { .. }));
    }

    #[test]
    fn a_service_contract_out_of_range_is_judged_on_its_own() {
        let toml = "capabilities = [\"image.read\"]\n[[services]]\nid = \"sum\"\nkind = \"checksum\"\ntitle = \"Sum\"\nstorage_bytes = 2\n";
        let m = manifest(toml);
        assert_eq!(m.required_revision(), 3, "services imply revision 3");
        assert!(matches!(service(&m, &m.services[0]), Compatibility::OkOlder { .. }), "service revision 3 is still served");
        let m = manifest(&format!("{toml}contract = 2\n"));
        let Compatibility::NeedsNewerEditor { what } = service(&m, &m.services[0]) else { panic!() };
        assert!(what.contains("checksum contract 2") && what.contains("serves 1"), "{what}");
        assert!(plugin(&m).is_runnable(), "the plugin itself is fine");
    }

    #[test]
    fn min_editor_is_only_a_note() {
        let m = manifest("min_editor = \"0.2.0\"");
        assert!(editor_note(&m, "0.0.1").unwrap().contains("0.2.0"));
        assert!(editor_note(&m, "0.2").is_none());
        assert!(editor_note(&manifest(""), "0.0.1").is_none());
        assert!(plugin(&m).is_runnable());
    }

    #[test]
    fn settings_hosts_accounts_and_the_new_capabilities_imply_revision_4() {
        let net = "capabilities = [\"net\"]\nhosts = [\"api.example.com\"]";
        for (extra, what) in [
            (net, "net and hosts"),
            ("capabilities = [\"install.serial\"]", "install.serial"),
            ("capabilities = [\"machine.id\"]", "machine.id"),
            ("[[settings]]\nid = \"a\"\nlabel = \"A\"", "a setting"),
        ] {
            // Settings are a table: they must come after the plain keys, so build the text by hand.
            let text = if extra.starts_with('[') {
                format!(
                    "id = \"p\"\nname = \"P\"\nversion = \"1\"\ninterface = 1\nwasm = \"p.wasm\"\n\n{extra}\n\n[[commands]]\nid = \"go\"\ntitle = \"Go\"\n"
                )
            } else {
                format!(
                    "id = \"p\"\nname = \"P\"\nversion = \"1\"\ninterface = 1\nwasm = \"p.wasm\"\n{extra}\n\n[[commands]]\nid = \"go\"\ntitle = \"Go\"\n"
                )
            };
            let m = Manifest::parse(&text).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(m.required_revision(), 4, "{what}");
            assert!(plugin(&m).is_runnable(), "{what}");
        }
        let account = format!(
            "id = \"p\"\nname = \"P\"\nversion = \"1\"\ninterface = 1\nwasm = \"p.wasm\"\n{net}\n\n[account]\ntitle = \"T\"\nmode = \"browser\"\n\n[[commands]]\nid = \"go\"\ntitle = \"Go\"\n"
        );
        assert_eq!(Manifest::parse(&account).unwrap().required_revision(), 4, "an account");
    }

    #[test]
    fn an_older_editor_refuses_a_reversed_rows_detector_before_it_runs() {
        let m = Manifest::parse(include_str!("../../le-ext-sdk/examples/reversed-rows/plugin.toml")).unwrap();
        assert_eq!(m.required_revision(), 5);
        assert!(plugin(&m).is_runnable());
        let table = InterfaceSupport { max_revision: 4, ..SUPPORTED[0] };
        let Compatibility::NeedsNewerEditor { what } = revision(&m, &table) else { panic!() };
        assert!(
            what.contains("needs revision 5")
                && what.contains("provides revision 4")
                && what.contains("build of the plugin for revision 4 or lower"),
            "{what}"
        );
        // And an editor of revision 3 reading a plugin that implies 4.
        let table = InterfaceSupport { max_revision: 3, ..SUPPORTED[0] };
        let m = manifest("capabilities = [\"install.serial\"]");
        assert_eq!(m.required_revision(), 4);
        assert!(!revision(&m, &table).is_runnable(), "an editor serving 3 would refuse it for revision 4");
    }

    #[test]
    fn a_ribbon_implies_revision_six_without_lowering_a_higher_explicit_revision() {
        let ribbon = r#"[ribbon]
title = "Tools"
[[ribbon.groups]]
title = "Commands"
commands = [{ command = "go" }]"#;
        let m = manifest(ribbon);
        assert_eq!(m.required_revision(), 6);
        assert!(plugin(&m).is_runnable());
        let older = InterfaceSupport { max_revision: 5, ..SUPPORTED[0] };
        assert!(!revision(&m, &older).is_runnable());
        assert_eq!(manifest(&format!("revision = 4\n{ribbon}")).required_revision(), 6);
        assert_eq!(manifest(&format!("revision = 9\n{ribbon}")).required_revision(), 9);
    }

    #[test]
    fn the_support_table_follows_the_interface_revision_and_lists_the_network_functions() {
        let s = support(1).unwrap();
        assert_eq!(s.max_revision, 7);
        for f in ["http_request", "http_response_read"] {
            assert!(s.functions.iter().any(|(n, cap)| *n == f && *cap == Some(Capability::Net)), "{f}");
        }
    }
}
