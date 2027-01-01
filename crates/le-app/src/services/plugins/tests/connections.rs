use super::*;
use crate::services::extensions::{
    Blocked, FILE_NAME, Status as State,
    tests::{FakeFactory, TempDir, start_gated},
};
use le_ext::package;
use le_services::ui::{Extension, ExtensionFactory, ExtensionInfo, HostContext};

const PROFILE: &str = r#"id = "example"
connection = "example"
name = "extension Example"
version = "1.2.3"
author = "Fakers Ltd"
interface = 1
revision = 6
wasm = "connection.wasm"
"#;

struct Provider(Box<dyn ExtensionFactory>);

impl ExtensionFactory for Provider {
    fn info(&self) -> ExtensionInfo {
        ExtensionInfo { name: "extension Example", ..self.0.info() }
    }
    fn connection_manifest(&self) -> Option<&'static str> {
        Some(PROFILE)
    }
    fn start(&self, host: &HostContext<'_>) -> Result<Box<dyn Extension>, String> {
        self.0.start(host)
    }
}

fn start(dir: &Path, accept: bool) -> PluginsWindow {
    let (factory, _) = FakeFactory::new("example");
    let provider = Provider(factory);
    if accept {
        Blocked::accepting(&[provider.info()]).save(&dir.join(FILE_NAME)).unwrap();
    }
    let mut w = PluginsWindow::with_paths(dir.join("plugins"), Some(dir.join("plugins.json")), None, Limits::default());
    let immediate = w.register_connections(vec![Box::new(provider)], false);
    assert!(immediate.is_empty());
    w.extensions = start_gated(immediate, Some(dir), false, false, &[], false).1;
    w.rescan();
    w.finish_checks();
    w.pump(&egui::Context::default());
    w
}

#[test]
fn verified_download_asks_again_until_disabled_and_honours_the_saved_block() {
    use egui_kittest::kittest::Queryable;
    let dir = TempDir::new("signed-account");
    let launch = || {
        let (factory, seen) = FakeFactory::new("example");
        let mut w = PluginsWindow::with_paths(dir.0.join("plugins"), Some(dir.0.join("plugins.json")), None, Limits::default());
        w.extensions = start_gated(vec![], Some(&dir.0), false, false, &[], false).1;
        w.register_companion(Box::new(Provider(factory)));
        w.rescan();
        w.finish_checks();
        (w, seen)
    };
    let dialog = |w| {
        egui_kittest::Harness::builder().with_size([680., 500.]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, w: &mut PluginsWindow| {
                w.startup_login(ui.ctx());
            },
            w,
        )
    };
    let (w, seen) = launch();
    let mut h = dialog(w);
    h.run();
    assert!(h.state().awaiting_login());
    assert_eq!(seen.lock().unwrap().starts, 1);
    assert!(h.state_mut().extensions.take_started().is_none());
    h.get_by_label("Disable extension");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.state().awaiting_login());
    assert!(!dir.0.join(FILE_NAME).exists());
    drop(h);

    let (w, _) = launch();
    let mut h = dialog(w);
    h.run();
    h.get_by_label("Disable extension").click();
    h.run();
    assert!(!h.state().awaiting_login());
    assert!(h.state_mut().extensions.take_started().is_none());
    assert!(Blocked::load(&dir.0.join(FILE_NAME)).is_blocked("example"));
    drop(h);

    let (w, seen) = launch();
    let mut h = dialog(w);
    h.run();
    assert!(!h.state().awaiting_login());
    assert_eq!(h.state().extensions.status("example"), Some(&State::Blocked));
    assert_eq!(seen.lock().unwrap().starts, 0);
}

#[test]
fn connection_review_shows_a_summary_with_expandable_data_use() {
    use egui_kittest::kittest::Queryable;
    let dir = TempDir::new("connection-summary");
    let mut h = egui_kittest::Harness::builder()
        .with_size([680., 500.])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, w: &mut PluginsWindow| w.extensions.show_acceptance(ui.ctx()), start(&dir.0, false));
    h.run();
    h.get_by_label("Does fake things.");
    assert!(h.query_by_label("the fake gateway at fake.example").is_none());
    h.get_by_label("Permissions & data use").click();
    h.run();
    h.get_by_label("the fake gateway at fake.example");
    h.get_by_label("Enable").click();
    h.run();
    assert!(h.state_mut().extensions.take_started().is_some());
}

#[test]
fn one_package_one_consent_and_removal_persists() {
    let dir = TempDir::new("connection");
    let mut w = start(&dir.0, false);
    assert_eq!(w.extensions.status("example"), Some(&State::NeedsAcceptance));
    assert!(w.extensions.take_started().is_none());
    let mut w = start(&dir.0, true);
    let account = w.extensions.take_started().unwrap();
    let tiles = w.installed(Some(&account));
    assert_eq!(tiles.len(), 1);
    assert_eq!(tiles[0].key, PluginKey::Connection("example"));
    let f = w.connection_file("example").unwrap().clone();
    package::remove(&w.manager.folder, &f).unwrap();
    w.extensions.forget_connection("example");
    let w = start(&dir.0, false);
    assert!(w.extensions.is_empty() && w.manager.found.is_empty());
    let review =
        package::review_bytes(w.manager.host(), &w.manager.folder, package::connection_bytes(PROFILE.as_bytes()).unwrap()).unwrap();
    w.manager.connections.accepts(&review).unwrap();
    review.install(false).unwrap();
    let mut w = start(&dir.0, false);
    assert_eq!(w.extensions.status("example"), Some(&State::NeedsAcceptance));
    assert!(w.extensions.take_started().is_none());
}

#[test]
fn changed_or_duplicate_packages_cannot_activate_a_trusted_service() {
    let dir = TempDir::new("connection-check");
    let mut w = start(&dir.0, true);
    assert!(w.extensions.take_started().is_some());
    let path = w.connection_file("example").unwrap().folder.clone();
    let modified = format!("{PROFILE}description = 'Different'\n");
    let bytes = package::connection_bytes(modified.as_bytes()).unwrap();
    let review = package::review_bytes(w.manager.host(), &w.manager.folder, bytes.clone()).unwrap();
    assert!(w.manager.connections.accepts(&review).is_err());
    std::fs::write(&path, bytes).unwrap();
    let mut changed = start(&dir.0, false);
    assert!(changed.extensions.take_started().is_none());
    assert_eq!(changed.installed(None)[0].status, "Unavailable");
    std::fs::write(&path, package::connection_bytes(PROFILE.as_bytes()).unwrap()).unwrap();
    std::fs::copy(&path, path.with_file_name("other.ltplugin")).unwrap();
    let mut duplicate = start(&dir.0, false);
    assert!(duplicate.extensions.take_started().is_none());
    assert!(duplicate.manager.found.iter().all(|f| f.manifest.is_err()));
}

fn prior_install(dir: &Path, installed: &str, trusted: Option<&str>) -> PathBuf {
    let root = dir.join("plugins");
    package::install_connection(&root, installed.as_bytes()).unwrap();
    let mut settings = PluginSettings::default();
    settings.offered.insert("example".into());
    if let Some(text) = trusted {
        settings.bundled_hashes.insert("example".into(), package::connection_hash(text.as_bytes()).unwrap());
    }
    settings.save(&dir.join("plugins.json")).unwrap();
    root.join("example.ltplugin")
}

#[test]
fn a_removed_bundle_is_not_installed_again_when_plugins_json_cannot_be_read() {
    let dir = TempDir::new("connection-damaged-settings");
    let damaged = br#"{"schemaVersion": 1, "offered": ["exam"#;
    std::fs::write(dir.0.join("plugins.json"), damaged).unwrap();
    let w = start(&dir.0, false);
    assert!(w.connection_file("example").is_none(), "a removal that can no longer be read still holds");
    assert!(!dir.0.join("plugins").join("example.ltplugin").exists());
    assert_eq!(std::fs::read(dir.0.join("plugins.json")).unwrap(), damaged, "and the file is left as it was");
    // With no file at all it is a first run, and the bundle is offered once.
    std::fs::remove_file(dir.0.join("plugins.json")).unwrap();
    assert!(start(&dir.0, false).connection_file("example").is_some());
}

#[test]
fn upgrades_only_a_known_previous_bundle_and_preserves_consent() {
    let dir = TempDir::new("connection-upgrade");
    let old = PROFILE.replace("1.2.3", "1.2.2");
    let path = prior_install(&dir.0, &old, Some(&old));
    let mut w = start(&dir.0, false);
    let settings = PluginSettings::load(&dir.0.join("plugins.json"));
    assert_eq!(settings.bundled_hashes["example"], package::connection_hash(PROFILE.as_bytes()).unwrap());
    assert_eq!(std::fs::read(path).unwrap(), package::connection_bytes(PROFILE.as_bytes()).unwrap());
    assert_eq!(w.extensions.status("example"), Some(&State::NeedsAcceptance));
    assert!(w.extensions.take_started().is_none());
}

#[test]
fn legacy_bundles_require_an_exact_match_and_upgrades_cannot_overwrite_changes_or_downgrade() {
    let dir = TempDir::new("connection-legacy");
    prior_install(&dir.0, PROFILE, None);
    let w = start(&dir.0, false);
    let settings = PluginSettings::load(&dir.0.join("plugins.json"));
    assert_eq!(settings.bundled_hashes["example"], w.connection_file("example").unwrap().hash);

    let old = PROFILE.replace("1.2.3", "1.2.2");
    let changed = format!("{old}description = 'Local changes'\n");
    let newer = PROFILE.replace("1.2.3", "1.2.4");
    for (installed, known) in [(&old, None), (&changed, Some(old.as_str())), (&newer, Some(newer.as_str()))] {
        let dir = TempDir::new("connection-protected");
        let path = prior_install(&dir.0, installed, known);
        let w = start(&dir.0, true);
        assert!(w.extensions.is_empty());
        assert_eq!(std::fs::read(path).unwrap(), package::connection_bytes(installed.as_bytes()).unwrap());
    }
}
