//! The providers of services (plugins, extensions) as the editor's windows
//! name them. A window never needs to know where a service comes from: it
//! asks the [`ServiceRegistry`] and says who provided what with these words.

use std::collections::BTreeMap;

use le_core::provenance::ProviderRecord;
use le_services::provide::Unavailable;
use le_services::{ProviderInfo, ProviderSource, ProviderState, ServiceKind, ServiceRegistry};

/// The registry, and the names of the plugins in it (a provider's own name is
/// its service's title; the plugin's name is what the user installed).
#[derive(Clone, Copy)]
pub struct Providers<'a> {
    pub registry: &'a ServiceRegistry,
    pub plugin_names: &'a BTreeMap<String, String>,
}

impl<'a> Providers<'a> {
    pub fn new(registry: &'a ServiceRegistry, plugin_names: &'a BTreeMap<String, String>) -> Self {
        Providers { registry, plugin_names }
    }

    /// Where a provider comes from, for a sentence: "plugin 16-bit additive
    /// checksum 1.0.0", "extension Example 0.0.1", "built in".
    pub fn origin(&self, info: &ProviderInfo) -> String {
        match &info.source {
            ProviderSource::BuiltIn => "built in".into(),
            ProviderSource::Extension => format!("extension {} {}", info.name, info.version).trim().to_string(),
            ProviderSource::Plugin { .. } => {
                let plugin = info.id.split('/').next().unwrap_or_default();
                let name = self.plugin_names.get(plugin).map_or(info.name.as_str(), String::as_str);
                format!("plugin {name} {}", info.version).trim().to_string()
            }
        }
    }

    /// "Sum16 \u{2014} from plugin Sum16 Example 0.1.0".
    pub fn described(&self, what: &str, info: &ProviderInfo) -> String {
        match info.source {
            ProviderSource::BuiltIn => format!("{what} \u{2014} built in"),
            _ => format!("{what} \u{2014} from {}", self.origin(info)),
        }
    }

    /// Every registered service, kind by kind, each with its state.
    pub fn lines(&self) -> Vec<ServiceLine> {
        let mut out: Vec<ServiceLine> = self
            .registry
            .providers()
            .into_iter()
            .map(|(kind, info)| ServiceLine { kind, info: info.clone(), state: self.registry.state_of(&info.id) })
            .collect();
        out.sort_by_key(|l| l.kind);
        out
    }

    /// One service as a sentence: its kind, name, contract, state and where
    /// the editor uses it.
    pub fn line_text(&self, l: &ServiceLine) -> String {
        let state = match l.state.message() {
            None => l.state.label().to_string(),
            Some(why) => format!("{}: {why}", l.state.label()),
        };
        format!("{}: {} (contract {}), {state}. Used in: {}.", l.kind.title(), l.info.name, l.info.contract, l.kind.used_by())
    }

    /// A service the editor was offered and did not take, with the reason.
    pub fn left_out_text(&self, u: &Unavailable) -> String {
        format!(
            "Left out: {}: {} (contract {}): {}. It would be used in: {}.",
            u.kind.title(),
            u.provider.name,
            u.provider.contract,
            u.reason.trim_end_matches('.'),
            u.kind.used_by()
        )
    }

    /// The services of one plugin, registered or left out, as sentences.
    pub fn plugin_lines(&self, plugin_id: &str, left_out: &[Unavailable]) -> Vec<String> {
        let own = |id: &str| id.strip_prefix(plugin_id).is_some_and(|rest| rest.starts_with('/'));
        let mut out: Vec<String> = self.lines().iter().filter(|l| own(&l.info.id)).map(|l| self.line_text(l)).collect();
        out.extend(left_out.iter().filter(|u| own(&u.provider.id)).map(|u| self.left_out_text(u)));
        out
    }

    /// The services that come from extensions.
    pub fn extension_lines(&self) -> Vec<String> {
        self.lines().iter().filter(|l| l.info.source == ProviderSource::Extension).map(|l| self.line_text(l)).collect()
    }

    /// The provider as a project file records it.
    pub fn record(&self, info: &ProviderInfo) -> ProviderRecord {
        info.record()
    }
}

/// One registered service and whether it can be used now.
#[derive(Clone, Debug)]
pub struct ServiceLine {
    pub kind: ServiceKind,
    pub info: ProviderInfo,
    pub state: ProviderState,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_provider_is_named_by_what_the_user_installed() {
        let registry = ServiceRegistry::new();
        let names = BTreeMap::from([("sum16-checksum".to_string(), "16-bit additive checksum".to_string())]);
        let p = Providers::new(&registry, &names);
        let plugin = ProviderInfo {
            id: "sum16-checksum/sum16".into(),
            name: "16-bit additive sum".into(),
            version: "1.0.0".into(),
            source: ProviderSource::Plugin { hash: "h".into() },
            contract: 1,
        };
        assert_eq!(p.described("Sum16", &plugin), "Sum16 \u{2014} from plugin 16-bit additive checksum 1.0.0");
        let ext = ProviderInfo { id: "x".into(), name: "Fake".into(), version: "2".into(), source: ProviderSource::Extension, contract: 1 };
        assert_eq!(p.origin(&ext), "extension Fake 2");
        let record = p.record(&plugin);
        assert_eq!((record.source.as_str(), record.plugin_hash.as_deref(), record.contract), ("plugin", Some("h"), 1));
        assert_eq!(p.origin(&ProviderInfo { source: ProviderSource::BuiltIn, ..ext }), "built in");
    }
}
