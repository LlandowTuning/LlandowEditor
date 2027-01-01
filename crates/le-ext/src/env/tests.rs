use super::*;
use crate::secrets::MemorySecretStore;

const TOML: &str = r#"
id = "acme"
name = "Acme"
version = "1"
interface = 1
wasm = "a.wasm"
capabilities = ["net"]
hosts = ["api.example.com"]

[account]
title = "Acme account"
mode = "browser"
status = true

[[settings]]
id = "region"
label = "Region"
kind = "choice"
choices = ["eu", "us"]
default = "eu"

[[settings]]
id = "server"
label = "Server"
required = true

[[settings]]
id = "token"
label = "API token"
kind = "secret"
required = true

[[commands]]
id = "go"
title = "Go"
"#;

fn temp() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("le-env-{}-{}", std::process::id(), le_core::maps::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn caps() -> BTreeSet<Capability> {
    BTreeSet::from([Capability::Net])
}

fn env_with(store: Arc<MemorySecretStore>, file: Option<PathBuf>) -> Environment {
    Environment::new(store, file, Identity::fixed(Some("LE-X"), Some("machine-secret")))
}

#[test]
fn settings_default_set_and_check() {
    let m = Manifest::parse(TOML).unwrap();
    let env = Environment::in_memory();
    assert_eq!(env.setting(&m, "region").unwrap(), "eu", "the default");
    env.set_setting(&m, "region", "us").unwrap();
    assert_eq!(env.setting(&m, "region").unwrap(), "us");
    assert!(env.set_setting(&m, "region", "asia").is_err());
    assert!(env.set_setting(&m, "nothing", "x").is_err());
    assert!(env.set_setting(&m, "server", &"x".repeat(4097)).is_err());
    env.set_setting(&m, "region", "").unwrap();
    assert_eq!(env.setting(&m, "region").unwrap(), "eu", "cleared: back to the default");
    let all = env.settings(&m).unwrap();
    assert_eq!(all.keys().collect::<Vec<_>>(), vec!["region", "server", "token"]);
}

#[test]
fn a_secret_goes_to_the_credential_store_and_never_to_the_file() {
    let m = Manifest::parse(TOML).unwrap();
    let (dir, store) = (temp(), Arc::new(MemorySecretStore::new()));
    let file = dir.join(FILE_NAME);
    let env = env_with(store.clone(), Some(file.clone()));
    env.set_setting(&m, "server", "https://acme.example").unwrap();
    env.set_setting(&m, "token", "s3cret-value").unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("s3cret-value"), "{text}");
    assert!(text.contains("https://acme.example") && text.contains("\"token\""), "the name of the secret is kept, not its value: {text}");
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["schemaVersion"], SETTINGS_VERSION);
    // The credential store entry's name includes the plugin id.
    assert_eq!(store.keys(), vec!["plugin:acme:setting:token".to_string()]);
    assert_eq!(store.get("plugin:acme:setting:token").unwrap().as_deref(), Some("s3cret-value"));
    // A fresh environment over the same file and store sees both.
    let again = env_with(store.clone(), Some(file.clone()));
    assert_eq!(again.setting(&m, "server").unwrap(), "https://acme.example");
    assert_eq!(again.setting(&m, "token").unwrap(), "s3cret-value");
    // Clearing a secret removes it from the store.
    again.set_setting(&m, "token", "").unwrap();
    assert!(store.keys().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_required_empty_setting_means_needs_configuration_with_the_documented_message() {
    let m = Manifest::parse(TOML).unwrap();
    let env = Environment::in_memory();
    assert_eq!(env.state_of(&m, &caps()), ProviderState::NeedsConfiguration { message: "Acme: Server is not set".into() });
    env.set_setting(&m, "server", "s").unwrap();
    assert_eq!(env.state_of(&m, &caps()), ProviderState::NeedsConfiguration { message: "Acme: API token is not set".into() });
    env.set_setting(&m, "token", "t").unwrap();
    // Now only the sign-in is missing.
    assert_eq!(env.state_of(&m, &caps()), ProviderState::NeedsSignIn { message: "Acme account: sign in to use this".into() });
    // A whitespace-only value is empty too.
    env.set_setting(&m, "server", "   ").unwrap();
    assert!(matches!(env.state_of(&m, &caps()), ProviderState::NeedsConfiguration { .. }));
}

fn ready_env(m: &Manifest) -> Environment {
    let env = Environment::in_memory();
    env.set_setting(m, "server", "s").unwrap();
    env.set_setting(m, "token", "t").unwrap();
    env
}

#[test]
fn a_session_makes_it_ready_and_status_overrides() {
    let m = Manifest::parse(TOML).unwrap();
    let env = ready_env(&m);
    env.set_session("acme", Session::new("opaque".into(), "Dai".into(), Some(2_000_000_000)).unwrap()).unwrap();
    assert_eq!(env.state_at(&m, &caps(), 1_000), ProviderState::Ready, "ready until the first status answer");
    env.set_status("acme", Some(ProviderState::Unavailable { reason: "the service is down".into() }));
    assert_eq!(env.state_at(&m, &caps(), 1_000), ProviderState::Unavailable { reason: "the service is down".into() });
    env.set_status("acme", Some(ProviderState::NeedsSignIn { message: "token expired".into() }));
    assert_eq!(env.state_at(&m, &caps(), 1_000).label(), "needs sign-in");
    // A new setting drops the cached answer: it has to be asked again.
    env.set_setting(&m, "region", "us").unwrap();
    assert_eq!(env.status("acme"), None);
    // Without the net capability it cannot be used at all.
    let state = env.state_at(&m, &BTreeSet::new(), 1_000);
    assert!(matches!(&state, ProviderState::Unavailable { reason } if reason.contains("\"net\"")), "{state:?}");
}

#[test]
fn an_expired_session_is_dropped_and_forgotten() {
    let m = Manifest::parse(TOML).unwrap();
    let store = Arc::new(MemorySecretStore::new());
    let env = env_with(store.clone(), None);
    env.set_setting(&m, "server", "s").unwrap();
    env.set_setting(&m, "token", "t").unwrap();
    env.set_session("acme", Session::new("opaque".into(), "Dai".into(), Some(100)).unwrap()).unwrap();
    assert!(env.session_at("acme", 99).unwrap().is_some());
    assert!(env.session_at("acme", 100).unwrap().is_none(), "expiry is inclusive");
    assert!(matches!(env.state_at(&m, &caps(), 200), ProviderState::NeedsSignIn { .. }));
    assert!(!store.keys().iter().any(|k| k.ends_with(":session")), "gone from the credential store");
}

#[test]
fn the_session_lives_only_in_the_credential_store_under_the_plugin_id() {
    let store = Arc::new(MemorySecretStore::new());
    let dir = temp();
    let env = env_with(store.clone(), Some(dir.join(FILE_NAME)));
    let session = Session::new("SESSION-TEXT-123".into(), "Dai".into(), None).unwrap();
    env.set_session("acme", session.clone()).unwrap();
    assert_eq!(store.keys(), vec!["plugin:acme:session".to_string()]);
    // A new environment reads it back; another plugin does not see it.
    let again = env_with(store.clone(), None);
    assert_eq!(again.session("acme").unwrap().unwrap().name, "Dai");
    assert!(again.session("other").unwrap().is_none());
    // Nothing is written to a plain file.
    assert!(!dir.join(FILE_NAME).exists() || !std::fs::read_to_string(dir.join(FILE_NAME)).unwrap().contains("SESSION-TEXT"));
    // Debug says nothing.
    assert!(!format!("{session:?}").contains("SESSION-TEXT") && !format!("{session:?}").contains("Dai"));
    let m = Manifest::parse(TOML).unwrap();
    let env_debug = format!("{:?}", again.env_for(&m, &caps()).unwrap());
    assert!(!env_debug.contains("SESSION-TEXT") && !env_debug.contains("machine-secret"), "{env_debug}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_session_must_fit() {
    assert!(Session::new(String::new(), "x".into(), None).is_err());
    assert!(Session::new("x".repeat(16 * 1024), "x".into(), None).is_ok());
    assert!(Session::new("x".repeat(16 * 1024 + 1), "x".into(), None).is_err());
    assert!(Session::new("x".into(), "n".repeat(129), None).is_err());
    assert!(Session::new("x".into(), "a\nb".into(), None).is_err());
    // A long session survives a store with short entries.
    let store = Arc::new(MemorySecretStore::with_limit(100));
    let env = env_with(store, None);
    let long = "z".repeat(16 * 1024);
    env.set_session("p", Session::new(long.clone(), "n".into(), None).unwrap()).unwrap();
    let again = Environment::new(env.secrets.clone(), None, Identity::none());
    assert_eq!(again.session("p").unwrap().unwrap().secret(), long);
}

#[test]
fn forget_removes_settings_secrets_and_the_session_only_when_asked() {
    let m = Manifest::parse(TOML).unwrap();
    let (dir, store) = (temp(), Arc::new(MemorySecretStore::new()));
    let file = dir.join(FILE_NAME);
    let env = env_with(store.clone(), Some(file.clone()));
    env.set_setting(&m, "server", "s").unwrap();
    env.set_setting(&m, "token", "t").unwrap();
    env.set_session("acme", Session::new("x".into(), "n".into(), None).unwrap()).unwrap();
    env.set_setting(&Manifest::parse(&TOML.replace("id = \"acme\"", "id = \"keep\"")).unwrap(), "server", "other").unwrap();
    // Nothing is forgotten by anything else (a grant being revoked, say).
    assert_eq!(store.keys().len(), 2);
    env.forget("acme").unwrap();
    assert!(store.keys().is_empty(), "{:?}", store.keys());
    assert_eq!(env.setting(&m, "server").unwrap(), "");
    let again = env_with(store, Some(file.clone()));
    assert_eq!(again.setting(&m, "server").unwrap(), "");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("\"acme\"") && text.contains("keep"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_newer_settings_file_is_not_read_and_is_copied_aside_before_it_is_overwritten() {
    let m = Manifest::parse(TOML).unwrap();
    let dir = temp();
    let file = dir.join(FILE_NAME);
    let newer = br#"{"schemaVersion": 9, "plugins": {"acme": {"values": {"server": "from the future"}}}}"#;
    std::fs::write(&file, newer).unwrap();
    let env = env_with(Arc::new(MemorySecretStore::new()), Some(file.clone()));
    assert_eq!(env.setting(&m, "server").unwrap(), "", "not read");
    assert_eq!(std::fs::read(&file).unwrap(), newer, "loading changes nothing");
    env.set_setting(&m, "server", "now").unwrap();
    assert_eq!(std::fs::read(dir.join("plugin-settings.json.newer-9.bak")).unwrap(), newer);
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(json["schemaVersion"], SETTINGS_VERSION);
    // Nor is one with no version, from an older editor.
    let old = br#"{"plugins": {"acme": {"values": {"server": "old"}}}}"#;
    std::fs::write(&file, old).unwrap();
    let env = env_with(Arc::new(MemorySecretStore::new()), Some(file.clone()));
    assert_eq!(env.setting(&m, "server").unwrap(), "");
    env.set_setting(&m, "server", "now").unwrap();
    assert_eq!(std::fs::read(le_core::userfile::unreadable_path(&file, old)).unwrap(), old);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_call_environment_holds_what_the_plugin_may_be_given() {
    let m = Manifest::parse(TOML).unwrap();
    let env = env_with(Arc::new(MemorySecretStore::new()), None);
    env.set_setting(&m, "server", "s").unwrap();
    let e = env.env_for(&m, &caps()).unwrap();
    assert_eq!(e.settings["server"], "s");
    assert_eq!(e.serial.as_deref(), Some("LE-X"));
    assert!(e.machine_secret.is_none(), "the machine secret only travels with machine.id");
    let with_machine = env.env_for(&m, &BTreeSet::from([Capability::Net, Capability::MachineId])).unwrap();
    assert!(with_machine.machine_secret.is_some());
}

#[test]
fn a_settings_file_with_a_field_of_the_wrong_kind_is_kept_before_it_is_overwritten() {
    let m = Manifest::parse(TOML).unwrap();
    let dir = temp();
    let file = dir.join(FILE_NAME);
    let wrong = br#"{"schemaVersion":1,"plugins":5}"#;
    std::fs::write(&file, wrong).unwrap();
    let env = env_with(Arc::new(MemorySecretStore::new()), Some(file.clone()));
    env.set_setting(&m, "region", "us").unwrap();
    assert_eq!(std::fs::read(le_core::userfile::unreadable_path(&file, wrong)).unwrap(), wrong);
    let _ = std::fs::remove_dir_all(&dir);
}
