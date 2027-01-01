use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use le_services::Services;
use le_services::ui::ExtensionUse;
use std::sync::{Arc, Mutex};

/// A throw-away folder that is removed again.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("le-extensions-{name}-{}-{}", std::process::id(), le_core::maps::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What a fake factory saw.
#[derive(Default)]
pub struct Seen {
    pub starts: usize,
    pub options: Vec<(String, String)>,
    pub client_build: String,
    pub config_dir: Option<PathBuf>,
    pub install_serial: Option<String>,
    pub machine_ident: Option<String>,
}

pub const FAKE_USES: &[ExtensionUse] = &[
    ExtensionUse { kind: UseKind::Network, detail: "the fake gateway at fake.example" },
    ExtensionUse { kind: UseKind::SignIn, detail: "a fake account" },
];

pub(crate) struct TestAccount {
    pub(crate) state: Arc<Mutex<ProviderState>>,
    pub(crate) services: Services,
}

impl Extension for TestAccount {
    fn name(&self) -> &str {
        "Test account"
    }
    fn begin_frame(&mut self) {}
    fn covers(&self) -> bool {
        false
    }
    fn show_cover(&mut self, _ui: &mut egui::Ui) {}
    fn state(&self) -> ProviderState {
        self.state.lock().unwrap().clone()
    }
    fn online(&self) -> bool {
        self.state().is_ready()
    }
    fn services(&self) -> Services {
        self.services.clone()
    }
    fn status_bar(&mut self, _ui: &mut egui::Ui) {}
    fn about_line(&self) -> Option<String> {
        None
    }
}

#[test]
fn startup_prompts_once_if_needed_and_never_after_sign_out() {
    let state = Arc::new(Mutex::new(ProviderState::Unavailable { reason: "Checking".into() }));
    let account =
        || Guarded::new(Box::new(TestAccount { state: state.clone(), services: Arc::new(le_services::testing::FakeServices::new()) }));
    let signed_out = ProviderState::NeedsSignIn { message: "Sign in".into() };
    let mut first = account();
    assert!(!first.take_startup_prompt());
    *state.lock().unwrap() = signed_out.clone();
    assert!(first.take_startup_prompt());
    assert!(!first.take_startup_prompt());

    *state.lock().unwrap() = ProviderState::Ready;
    let mut returning = account();
    assert!(!returning.take_startup_prompt());
    *state.lock().unwrap() = signed_out;
    assert!(!returning.take_startup_prompt());
}

#[test]
fn accepting_the_account_after_opening_identifies_once_when_ready() {
    let dir = TempDir::new("late-account");
    let mut h = crate::flow_tests::app_offering(&dir, ServiceRegistry::new());
    let root = dir.0.join("projects").join("read.ltproj");
    drop(le_core::project::Project::create(&root, "read", vec![1; 4096]).unwrap());
    assert!(h.state_mut().load_project(crate::ProjectTarget::Open(root)));
    h.run();
    assert!(h.state().application.queue().entries().is_empty());

    let state = Arc::new(Mutex::new(ProviderState::NeedsSignIn { message: "Sign in".into() }));
    let (fake, services) = le_services::testing::FakeServices::new().shared();
    h.state_mut().plugins.extensions.started = Some(Guarded::new(Box::new(TestAccount { state: state.clone(), services })));
    h.run();
    assert!(h.state().plugins.open);
    assert_eq!(h.state().application.queue().entries().len(), 1);
    assert_eq!(fake.count("identify"), 0);
    h.state_mut().plugins.open = false;
    *state.lock().unwrap() = ProviderState::Ready;
    crate::flow_tests::until(&mut h, "identification", |app| app.project.as_ref().unwrap().identity().is_some());
    *state.lock().unwrap() = ProviderState::NeedsSignIn { message: "Signed out".into() };
    h.run();
    assert!(!h.state().plugins.open);
    assert_eq!(fake.count("identify"), 1);
}

/// An extension that always covers the editor with a recognisable panel.
pub struct FakeExtension;

impl Extension for FakeExtension {
    fn name(&self) -> &str {
        "Fake"
    }
    fn begin_frame(&mut self) {}
    fn covers(&self) -> bool {
        true
    }
    fn show_cover(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Fake extension cover");
        });
    }
    fn online(&self) -> bool {
        false
    }
    fn services(&self) -> Services {
        Arc::new(le_services::testing::FakeServices::default())
    }
    fn status_bar(&mut self, _ui: &mut egui::Ui) {}
    fn about_line(&self) -> Option<String> {
        None
    }
}

pub struct FakeFactory {
    pub id: &'static str,
    pub options: &'static [&'static str],
    pub fail: Option<&'static str>,
    pub uses: &'static [ExtensionUse],
    pub seen: Arc<Mutex<Seen>>,
}

impl FakeFactory {
    #[allow(clippy::new_ret_no_self)] // a test helper that hands back the boxed factory and its shared record
    pub fn new(id: &'static str) -> (Box<dyn ExtensionFactory>, Arc<Mutex<Seen>>) {
        Self::with(id, &[], None)
    }

    pub fn with(
        id: &'static str,
        options: &'static [&'static str],
        fail: Option<&'static str>,
    ) -> (Box<dyn ExtensionFactory>, Arc<Mutex<Seen>>) {
        Self::declaring(id, options, fail, FAKE_USES)
    }

    pub fn declaring(
        id: &'static str,
        options: &'static [&'static str],
        fail: Option<&'static str>,
        uses: &'static [ExtensionUse],
    ) -> (Box<dyn ExtensionFactory>, Arc<Mutex<Seen>>) {
        let seen = Arc::new(Mutex::new(Seen::default()));
        (Box::new(FakeFactory { id, options, fail, uses, seen: seen.clone() }), seen)
    }
}

impl ExtensionFactory for FakeFactory {
    fn info(&self) -> ExtensionInfo {
        ExtensionInfo {
            id: self.id,
            name: "Fake",
            version: "1.2.3",
            publisher: "Fakers Ltd",
            description: "Does fake things.",
            uses: self.uses,
        }
    }
    fn options(&self) -> &'static [&'static str] {
        self.options
    }
    fn start(&self, host: &HostContext<'_>) -> Result<Box<dyn Extension>, String> {
        let mut seen = self.seen.lock().unwrap();
        seen.starts += 1;
        seen.options = host.options.to_vec();
        seen.client_build = host.client_build.to_string();
        seen.config_dir = host.config_dir.clone();
        seen.install_serial = host.install_serial.clone();
        seen.machine_ident = host.machine_ident.clone();
        match self.fail {
            Some(e) => Err(e.to_string()),
            None => Ok(Box::new(FakeExtension)),
        }
    }
}

/// What a [`FakeDetector`] was asked, and how it is to answer.
pub struct DetectorState {
    pub calls: usize,
    pub online: bool,
    pub scan_element: String,
    pub params: std::collections::BTreeMap<String, String>,
    pub ecu: Option<le_services::detect::EcuFacts>,
    pub image_len: usize,
    /// The next answer.
    pub answer: Result<le_services::detect::DetectOutput, String>,
    /// While set, a run waits (up to ten seconds) before it answers.
    pub hold: bool,
    /// While set, `detect` panics.
    pub panics: bool,
}

/// A map detector for tests, with its own id and pack so that the tests
/// need no real one: id "fake-detector", pack "Found maps".
pub struct FakeDetector(pub Arc<Mutex<DetectorState>>);

impl FakeDetector {
    pub fn new(answer: Result<le_services::detect::DetectOutput, String>) -> (Arc<FakeDetector>, Arc<Mutex<DetectorState>>) {
        let state = Arc::new(Mutex::new(DetectorState {
            calls: 0,
            online: false,
            scan_element: String::new(),
            params: Default::default(),
            ecu: None,
            image_len: 0,
            answer,
            hold: false,
            panics: false,
        }));
        (Arc::new(FakeDetector(state.clone())), state)
    }
}

impl le_services::detect::MapDetector for FakeDetector {
    fn uses_network(&self) -> bool {
        self.0.lock().unwrap().online
    }
    fn detect_for(
        &self,
        input: &le_services::detect::DetectInput<'_>,
        scan: &le_services::detect::ScanContext,
    ) -> Result<le_services::detect::DetectOutput, String> {
        self.0.lock().unwrap().scan_element.clone_from(&scan.element);
        self.detect(input)
    }

    fn info(&self) -> le_services::detect::DetectorInfo {
        use le_services::detect::{DetectorInfo, ParamInfo};
        const PARAMS: &[ParamInfo] = &[ParamInfo { id: "min_cells", label: "Smallest map (cells)", default: "4" }];
        DetectorInfo { id: "fake-detector", name: "Fake detection", pack: "Found maps", params: PARAMS }
    }

    fn detect(&self, input: &le_services::detect::DetectInput<'_>) -> Result<le_services::detect::DetectOutput, String> {
        {
            let mut s = self.0.lock().unwrap();
            s.calls += 1;
            s.params = input.params.clone();
            s.ecu = Some(input.ecu.clone());
            s.image_len = input.image.len();
        }
        if self.0.lock().unwrap().panics {
            panic!("the fake detector blew up");
        }
        for _ in 0..2000 {
            if !self.0.lock().unwrap().hold {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.0.lock().unwrap().answer.clone()
    }
}

/// An extension that offers a detector (or none) and covers the editor
/// only while `covers` is set.
pub struct DetectingExtension {
    pub detector: Option<Arc<dyn le_services::detect::MapDetector>>,
    pub covers: Arc<std::sync::atomic::AtomicBool>,
}

impl Extension for DetectingExtension {
    fn name(&self) -> &str {
        "Detecting"
    }
    fn begin_frame(&mut self) {}
    fn covers(&self) -> bool {
        self.covers.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn show_cover(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Detecting cover");
        });
    }
    fn online(&self) -> bool {
        false
    }
    fn services(&self) -> Services {
        Arc::new(le_services::testing::FakeServices::default())
    }
    fn status_bar(&mut self, _ui: &mut egui::Ui) {}
    fn about_line(&self) -> Option<String> {
        None
    }
    fn map_detector(&self) -> Option<Arc<dyn le_services::detect::MapDetector>> {
        self.detector.clone()
    }
}

/// The environment the tests give extensions: a serial number and a machine secret that are known.
pub fn test_env() -> Arc<Environment> {
    Arc::new(Environment::new(
        Arc::new(le_ext::secrets::MemorySecretStore::new()),
        None,
        le_ext::Identity::fixed(Some("LE-TEST-SERIAL"), Some("test-machine-secret")),
    ))
}

/// Start with the choices in `dir`'s file, plus acceptance of everything offered when `accept`
/// (the way tests that are not about acceptance get their extensions started).
pub(crate) fn start_gated(
    factories: Vec<Box<dyn ExtensionFactory>>,
    dir: Option<&Path>,
    ungated: bool,
    bench: bool,
    options: &[(String, String)],
    accept: bool,
) -> (Option<Guarded>, Registry) {
    let file = dir.map(|d| d.join(FILE_NAME));
    let mut choices = file.as_deref().map(Blocked::load).unwrap_or_default();
    if accept {
        for f in &factories {
            choices.accept(&f.info());
        }
    }
    let ctx = egui::Context::default();
    let env = test_env();
    let launch = Launch { dir, ungated, bench, egui_ctx: &ctx, client_build: "9.9.9", options, env: &env };
    start_with_choices(factories, choices, file, &launch)
}

pub(crate) fn start_with(
    factories: Vec<Box<dyn ExtensionFactory>>,
    dir: Option<&Path>,
    ungated: bool,
    bench: bool,
    options: &[(String, String)],
) -> (Option<Guarded>, Registry) {
    start_gated(factories, dir, ungated, bench, options, true)
}

#[test]
fn the_block_list_round_trips_through_its_file() {
    let dir = TempDir::new("roundtrip");
    let file = dir.0.join(FILE_NAME);
    let mut blocked = Blocked::default();
    blocked.set_blocked("b", true);
    blocked.set_blocked("a", true);
    blocked.set_blocked("c", true);
    blocked.set_blocked("c", false);
    blocked.save(&file).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap().replace(char::is_whitespace, ""), r#"{"schemaVersion":1,"blocked":["a","b"]}"#);
    let back = Blocked::load(&file);
    assert_eq!(back, blocked);
    assert!(back.is_blocked("a") && back.is_blocked("b") && !back.is_blocked("c"));
    // A folder that does not exist yet is created.
    let nested = dir.0.join("not").join("yet").join(FILE_NAME);
    blocked.save(&nested).unwrap();
    assert_eq!(Blocked::load(&nested), blocked);
}

#[test]
fn an_older_block_list_keeps_its_blocks_accepts_nothing_and_is_copied_aside() {
    let dir = TempDir::new("versioned");
    let file = dir.0.join(FILE_NAME);
    let old = br#"{"blocked": ["a"], "accepted": [{"id": "b", "version": "1", "usesHash": "h"}]}"#;
    std::fs::write(&file, old).unwrap();
    let blocked = Blocked::load(&file);
    assert!(blocked.is_blocked("a") && blocked.is_unknown(), "a block is never lost");
    assert!(blocked.accepted_of("b").is_none());
    blocked.save(&file).unwrap();
    let text: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(text["schemaVersion"], EXTENSIONS_VERSION);
    assert_eq!(text["blocked"], serde_json::json!(["a"]));
    assert_eq!(std::fs::read(le_core::userfile::unreadable_path(&file, old)).unwrap(), old);
}

#[test]
fn a_newer_block_list_keeps_its_blocks_accepts_nothing_and_is_copied_aside_once_before_it_is_overwritten() {
    let dir = TempDir::new("newer");
    let file = dir.0.join(FILE_NAME);
    let newer =
        br#"{"schemaVersion": 5, "blocked": ["a"], "accepted": [{"id": "b", "version": "1", "usesHash": "h"}], "reasons": {"a": "x"}}"#;
    std::fs::write(&file, newer).unwrap();
    let read = Blocked::load(&file);
    assert!(read.is_blocked("a") && read.is_unknown(), "a block that can be read is honoured");
    assert!(read.accepted_of("b").is_none(), "an acceptance may mean something else there");
    assert_eq!(std::fs::read(&file).unwrap(), newer);
    let mut blocked = Blocked::default();
    blocked.set_blocked("b", true);
    blocked.save(&file).unwrap();
    let copy = dir.0.join("extensions.json.newer-5.bak");
    assert_eq!(std::fs::read(&copy).unwrap(), newer);
    blocked.save(&file).unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), newer, "copied once");
    assert_eq!(Blocked::load(&file), blocked);
}

#[test]
fn a_missing_block_list_blocks_nothing_and_a_corrupt_one_is_unknown_and_kept() {
    let dir = TempDir::new("corrupt");
    let file = dir.0.join(FILE_NAME);
    assert_eq!(Blocked::load(&file), Blocked::default(), "missing");
    assert!(!Blocked::load(&file).is_unknown());
    let unknown = Blocked { unknown: true, ..Blocked::default() };
    for junk in ["", "not json", "[1,2]", r#"{"blocked": "some-extension"}"#, r#"{"blocked": [1, 2]}"#, "\u{0}\u{1}"] {
        std::fs::write(&file, junk).unwrap();
        assert_eq!(Blocked::load(&file), unknown, "{junk:?}");
    }
    // The damaged file is kept beside the one that replaces it.
    let damaged = br#"{"blocked": "some-extension"}"#;
    std::fs::write(&file, damaged).unwrap();
    let mut choices = Blocked::load(&file);
    choices.set_blocked("x", true);
    choices.save(&file).unwrap();
    choices.save(&file).unwrap();
    assert_eq!(std::fs::read(le_core::userfile::unreadable_path(&file, damaged)).unwrap(), damaged);
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 2, "one copy, and the new file");
    assert!(Blocked::load(&file).is_blocked("x") && !Blocked::load(&file).is_unknown());
    // Unknown extra keys are ignored; unknown ids are simply never matched.
    std::fs::write(&file, r#"{"schemaVersion": 1, "blocked": ["x"], "other": 1}"#).unwrap();
    let choices = Blocked::load(&file);
    assert!(choices.is_blocked("x") && !choices.is_unknown());
    std::fs::write(&file, r#"{"schemaVersion": 1}"#).unwrap();
    assert_eq!(Blocked::load(&file), Blocked::default());
    // A file without the number is an older one: its choices are unknown.
    std::fs::write(&file, "{}").unwrap();
    assert_eq!(Blocked::load(&file), unknown);
}

#[test]
fn extensions_start_unless_blocked_ungated_or_benchmarking() {
    let info = |id: &'static str| ExtensionInfo { id, name: "X", version: "1", publisher: "p", description: "d", uses: FAKE_USES };
    let infos = [info("a"), info("b")];
    let mut choices = Blocked::accepting(&infos);
    assert_eq!(to_start(&infos, &choices, false, false), vec![0, 1]);
    choices.set_blocked("a", true);
    assert_eq!(to_start(&infos, &choices, false, false), vec![1], "a blocked extension is not started");
    assert!(to_start(&infos, &Blocked::accepting(&infos), true, false).is_empty(), "--ungated");
    assert!(to_start(&infos, &Blocked::accepting(&infos), false, true).is_empty(), "--bench");
    assert!(to_start(&[], &choices, false, false).is_empty(), "the open build offers none");
    assert!(to_start(&infos, &Blocked::default(), false, false).is_empty(), "nothing accepted: nothing starts");
}

#[test]
fn an_unblocked_factory_is_started_with_what_the_host_knows() {
    let dir = TempDir::new("start");
    let (factory, seen) = FakeFactory::new("fake");
    let (running, registry) = start_with(vec![factory], Some(&dir.0), false, false, &[]);
    assert!(running.is_some_and(|e| e.covers()));
    assert_eq!(registry.status("fake"), Some(&Status::Running));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.starts, 1);
    assert_eq!(seen.client_build, "9.9.9");
    assert_eq!(seen.config_dir.as_deref(), Some(dir.0.as_path()));
}

#[test]
fn a_blocked_factory_is_never_started() {
    let dir = TempDir::new("blocked");
    let mut blocked = Blocked::default();
    blocked.set_blocked("fake", true);
    blocked.save(&dir.0.join(FILE_NAME)).unwrap();
    let (factory, seen) = FakeFactory::new("fake");
    let (running, registry) = start_with(vec![factory], Some(&dir.0), false, false, &[]);
    assert!(running.is_none());
    assert_eq!(registry.status("fake"), Some(&Status::Blocked));
    assert_eq!(seen.lock().unwrap().starts, 0);
    assert!(registry.problem().is_none(), "blocking is the user's choice, not a problem");
}

#[test]
fn ungated_and_bench_start_none() {
    for (ungated, bench) in [(true, false), (false, true), (true, true)] {
        let (factory, seen) = FakeFactory::new("fake");
        let (running, registry) = start_with(vec![factory], None, ungated, bench, &[]);
        assert!(running.is_none());
        assert_eq!(registry.status("fake"), Some(&Status::Skipped));
        assert_eq!(seen.lock().unwrap().starts, 0);
    }
}

#[test]
fn a_factory_that_fails_to_start_leaves_the_app_without_it() {
    let (failing, failed_seen) = FakeFactory::with("one", &[], Some("no network stack"));
    let (second, second_seen) = FakeFactory::new("two");
    let (running, registry) = start_with(vec![failing, second], None, false, false, &[]);
    assert_eq!(failed_seen.lock().unwrap().starts, 1);
    assert_eq!(registry.status("one"), Some(&Status::Failed("no network stack".into())));
    // The next factory still gets its turn.
    assert!(running.is_some());
    assert_eq!(second_seen.lock().unwrap().starts, 1);
    assert_eq!(registry.problem().as_deref(), Some("Fake did not start: no network stack. LlandowEditor is running without it."));

    let (failing, _) = FakeFactory::with("one", &[], Some("boom"));
    let (running, registry) = start_with(vec![failing], None, false, false, &[]);
    assert!(running.is_none());
    assert!(registry.problem().unwrap().contains("boom"));
}

#[test]
fn only_one_extension_runs_at_a_time() {
    let (a, a_seen) = FakeFactory::new("a");
    let (b, b_seen) = FakeFactory::new("b");
    let (running, registry) = start_with(vec![a, b], None, false, false, &[]);
    assert!(running.is_some());
    assert_eq!((a_seen.lock().unwrap().starts, b_seen.lock().unwrap().starts), (1, 0));
    assert_eq!(registry.status("b"), Some(&Status::NotNeeded));
}

#[test]
fn each_factory_gets_only_the_options_it_declared() {
    let options = vec![("--fake-gateway".to_string(), "http://x".to_string()), ("--other".to_string(), "y".to_string())];
    let (factory, seen) = FakeFactory::with("fake", &["--fake-gateway"], None);
    let _ = start_with(vec![factory], None, false, false, &options);
    assert_eq!(seen.lock().unwrap().options, vec![("--fake-gateway".to_string(), "http://x".to_string())]);
}

/// The selected native extension controls, without the manager header.
fn section(registry: Registry) -> Harness<'static, Registry> {
    let mut h = crate::test_harness()
        .with_size([700.0, 500.0])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, r: &mut Registry| r.show_controls(ui, 0), registry);
    h.run();
    h
}

#[test]
fn disabling_clears_approval_and_enabling_again_does_not_start_a_second_instance() {
    let dir = TempDir::new("toggle");
    let (factory, seen) = FakeFactory::new("fake");
    let (_running, registry) = start_with(vec![factory], Some(&dir.0), false, false, &[]);
    let mut h = section(registry);
    let (info, status) = h.state().entries().next().unwrap();
    assert_eq!((info.name, info.version, info.publisher, info.description), ("Fake", "1.2.3", "Fakers Ltd", "Does fake things."));
    assert_eq!(*status, Status::Running);
    h.get_by_label("Permissions & data use");
    assert!(h.query_by_label(UseKind::Network.describe()).is_none());
    h.get_by_label("Permissions & data use").click();
    h.run();
    h.get_by_label(UseKind::Network.describe());
    h.get_by_label("the fake gateway at fake.example");
    assert!(h.query_by_label_contains("Restart the editor").is_none(), "no note before a change");
    let file = dir.0.join(FILE_NAME);
    assert!(!file.exists());

    h.get_by_label("Disable").click();
    h.run();
    h.get_by_label("Restart the editor to disable this extension. It keeps running until then.");
    let off = Blocked::load(&file);
    assert!(off.is_blocked("fake"));
    assert!(off.accepted_of("fake").is_none());
    h.get_by_label(UseKind::Network.describe());
    h.get_by_label(UseKind::SignIn.describe());
    h.get_by_label("Enable").click();
    h.run();
    let on = Blocked::load(&file);
    assert!(!on.is_blocked("fake") && on.has_accepted(&info));
    assert!(h.query_by_label_contains("Restart the editor").is_none());
    assert_eq!(seen.lock().unwrap().starts, 1);
    // The running extension is left alone for this session.
    assert_eq!(h.state().status("fake"), Some(&Status::Running));
}

#[test]
fn controls_and_feedback_belong_to_the_selected_extension() {
    let dir = TempDir::new("select");
    let (a, _) = FakeFactory::new("first");
    let (b, _) = FakeFactory::new("second");
    let (_, registry) = start_with(vec![a, b], Some(&dir.0), false, false, &[]);
    assert_eq!(registry.entries().map(|(info, _)| info.id).collect::<Vec<_>>(), ["first", "second"]);
    let mut h = crate::test_harness()
        .with_size([620., 400.])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, (registry, selected): &mut (Registry, usize)| registry.show_controls(ui, *selected), (registry, 1));
    h.run();
    h.get_by_label("Disable").click();
    h.run();
    let saved = Blocked::load(&dir.0.join(FILE_NAME));
    assert!(!saved.is_blocked("first") && saved.is_blocked("second"));
    h.get_by_label_contains("Disabled. You can enable");
    assert!(saved.accepted_of("second").is_none());
    h.state_mut().1 = 0;
    h.run();
    h.get_by_label("Disable");
    assert!(h.query_by_label_contains("Disabled. You can enable").is_none());
}

#[test]
fn enabling_a_blocked_extension_starts_it_after_disclosure_and_a_failed_one_shows_why() {
    let dir = TempDir::new("shows");
    let mut blocked = Blocked::default();
    blocked.set_blocked("off", true);
    blocked.save(&dir.0.join(FILE_NAME)).unwrap();
    let (off, seen) = FakeFactory::new("off");
    let (running, registry) = start_gated(vec![off], Some(&dir.0), false, false, &[], false);
    assert!(running.is_none());
    let mut h = section(registry);
    h.get_by_label(UseKind::Network.describe());
    h.get_by_label("the fake gateway at fake.example");
    assert_eq!(seen.lock().unwrap().starts, 0);
    h.get_by_label("Enable").click();
    h.run();
    let saved = Blocked::load(&dir.0.join(FILE_NAME));
    assert!(!saved.is_blocked("off") && saved.has_accepted(&h.state().items[0].info));
    assert_eq!(seen.lock().unwrap().starts, 1);
    assert!(h.state_mut().take_started().is_some());

    let (bad, _) = FakeFactory::with("bad", &[], Some("no keyring"));
    let (_running, registry) = start_with(vec![bad], None, false, false, &[]);
    let mut h = section(registry);
    h.get_by_label("Could not start: no keyring");
    // With no settings folder a choice cannot be kept, and the window says so.
    h.get_by_label("Disable").click();
    h.run();
    h.get_by_label_contains("Could not save the choice");
}

#[test]
fn with_no_extensions_the_section_is_not_shown() {
    let (running, registry) = start_with(vec![], None, false, false, &[]);
    assert!(running.is_none() && registry.is_empty());
    let h = section(registry);
    assert!(h.query_by_label("Extensions").is_none());
    assert!(h.query_by_label("Enable").is_none() && h.query_by_label("Disable").is_none());
}

// --- accepting what an extension does ---------------------------------------

const OTHER_USES: &[ExtensionUse] = &[
    ExtensionUse { kind: UseKind::Network, detail: "the fake gateway at fake.example" },
    ExtensionUse { kind: UseKind::MachineIdent, detail: "to tell your computers apart" },
];

/// The acceptance dialog, drawn alone.
fn dialog(registry: Registry) -> Harness<'static, Registry> {
    let mut h = crate::test_harness()
        .with_size([800.0, 600.0])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, r: &mut Registry| r.show_acceptance(ui.ctx()), registry);
    h.run();
    h
}

#[test]
fn an_extension_nobody_accepted_is_never_started_and_waits_for_the_dialog() {
    let dir = TempDir::new("unaccepted");
    let (factory, seen) = FakeFactory::new("fake");
    let (running, registry) = start_gated(vec![factory], Some(&dir.0), false, false, &[], false);
    assert!(running.is_none());
    assert_eq!(registry.status("fake"), Some(&Status::NeedsAcceptance));
    assert_eq!(seen.lock().unwrap().starts, 0, "start was not called: none of its code ran");
    assert!(registry.problem().is_none(), "waiting to be asked is not a failure");
}

#[test]
fn the_real_start_asks_about_every_extension_that_is_not_in_the_file() {
    let dir = TempDir::new("real-start");
    let ctx = egui::Context::default();
    let env = test_env();
    let launch = Launch { dir: Some(&dir.0), ungated: false, bench: false, egui_ctx: &ctx, client_build: "1", options: &[], env: &env };
    let (factory, seen) = FakeFactory::new("fake");
    let (running, registry) = start(vec![factory], &launch);
    assert!(running.is_none());
    assert_eq!(registry.status("fake"), Some(&Status::NeedsAcceptance));
    assert_eq!(seen.lock().unwrap().starts, 0);
}

#[test]
fn accepting_starts_it_at_once_remembers_it_and_the_next_start_needs_no_question() {
    let dir = TempDir::new("accept");
    let (factory, seen) = FakeFactory::new("fake");
    let (running, registry) = start_gated(vec![factory], Some(&dir.0), false, false, &[], false);
    assert!(running.is_none());
    let mut h = dialog(registry);
    for line in [UseKind::Network.describe(), "the fake gateway at fake.example", UseKind::SignIn.describe(), "a fake account"] {
        h.get_by_label_contains(line);
    }
    h.get_by_label("Enable").click();
    h.run();
    assert_eq!(seen.lock().unwrap().starts, 1, "started at once, without a restart");
    assert_eq!(h.state().status("fake"), Some(&Status::Running));
    let started = h.state_mut().take_started().expect("handed to the app");
    assert!(started.covers());
    assert!(h.state_mut().take_started().is_none(), "only once");
    // Remembered: id, the version looked at, and the hash of what it declared.
    let saved = Blocked::load(&dir.0.join(FILE_NAME));
    let accepted = saved.accepted_of("fake").expect("recorded");
    assert_eq!((accepted.version.as_str(), accepted.uses_hash.len()), ("1.2.3", 64));
    let text: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.0.join(FILE_NAME)).unwrap()).unwrap();
    assert_eq!(text["accepted"][0]["id"], "fake");
    assert_eq!(text["accepted"][0]["usesHash"], accepted.uses_hash.as_str());
    // The next start goes straight through.
    let (factory, seen2) = FakeFactory::new("fake");
    let (running, registry) = start_gated(vec![factory], Some(&dir.0), false, false, &[], false);
    assert!(running.is_some());
    assert_eq!(registry.status("fake"), Some(&Status::Running));
    assert_eq!(seen2.lock().unwrap().starts, 1);
}

#[test]
fn the_dialog_names_the_extension_and_lists_every_declared_use() {
    let (factory, _) = FakeFactory::declaring(
        "fake",
        &[],
        None,
        &[
            ExtensionUse { kind: UseKind::Network, detail: "a" },
            ExtensionUse { kind: UseKind::SignIn, detail: "b" },
            ExtensionUse { kind: UseKind::CoversEditor, detail: "" },
            ExtensionUse { kind: UseKind::InstallSerial, detail: "c" },
            ExtensionUse { kind: UseKind::MachineIdent, detail: "d" },
            ExtensionUse { kind: UseKind::CredentialStore, detail: "e" },
            ExtensionUse { kind: UseKind::Provides, detail: "f" },
            ExtensionUse { kind: UseKind::Other, detail: "g" },
        ],
    );
    let (_, registry) = start_gated(vec![factory], None, false, false, &[], false);
    let h = dialog(registry);
    h.get_by_label("Fake 1.2.3");
    h.get_by_label("by Fakers Ltd");
    h.get_by_label("Does fake things.");
    for kind in [
        UseKind::Network,
        UseKind::SignIn,
        UseKind::CoversEditor,
        UseKind::InstallSerial,
        UseKind::MachineIdent,
        UseKind::CredentialStore,
        UseKind::Provides,
        UseKind::Other,
    ] {
        h.get_by_label_contains(kind.describe());
    }
    h.get_by_label("f");
    for b in ["Enable", "Not now", "Disable"] {
        h.get_by_label(b);
    }
}

#[test]
fn a_long_declaration_scrolls_without_hiding_the_consent_actions() {
    use crate::theme::{self, ThemeKind};
    const USES: &[ExtensionUse] = &[
        ExtensionUse {
            kind: UseKind::Network,
            detail: concat!(
                "The service checks your account when the editor opens. To identify a file it sends a fingerprint first. ",
                "If the service has no record of that fingerprint, it can ask for the whole file. ",
                "This can happen automatically for new files and pending requests when you reconnect. ",
                "The service stores approved files and the results in your account. ",
                "Your account owner may share those results with other authorised users."
            ),
        },
        ExtensionUse { kind: UseKind::SignIn, detail: "Your browser opens the account page on fake.example." },
        ExtensionUse { kind: UseKind::CredentialStore, detail: "The session is kept in the system credential store." },
        ExtensionUse { kind: UseKind::Provides, detail: "Local map detection and file identification." },
    ];
    for (size, scale, look, body) in [
        ([1024., 768.], 1.25, ThemeKind::Light, theme::BODY_SIZE),
        ([640., 360.], 1.5, ThemeKind::Dark, 18.),
        ([350., 460.], 2., ThemeKind::HighContrast, 24.),
    ] {
        let (factory, seen) = FakeFactory::declaring("demo", &[], None, USES);
        let (_, mut registry) = start_gated(vec![factory], None, false, false, &[], false);
        registry.items[0].info.name = "extension Sample";
        registry.items[0].info.description = "Identify ECU files, discover maps and compare results in your account.";
        let mut h = crate::test_harness()
            .with_size(size)
            .with_pixels_per_point(scale)
            .with_context_setup(theme::apply)
            .build_ui_state(|ui, r: &mut Registry| r.show_acceptance(ui.ctx()), registry);
        theme::apply_look(&h.ctx, look, body);
        h.run();
        h.run();
        #[cfg(feature = "render-tests")]
        if let Some(out) = std::env::var_os("LT_RENDER_DIR") {
            h.render().unwrap().save(PathBuf::from(out).join(format!("extension-consent-{}.png", scale * 100.))).unwrap();
        }
        let screen = h.ctx.content_rect();
        let actions = ["Disable", "Not now", "Enable"].map(|label| h.get_by_label(label).rect());
        for (i, rect) in actions.iter().enumerate() {
            assert!(screen.contains_rect(*rect), "{rect:?} outside {screen:?}");
            assert!(!actions[..i].iter().any(|other| other.intersects(*rect)));
        }
        h.get_by_label(USES.last().unwrap().detail).scroll_to_me();
        h.run();
        h.run();
        let last = h.get_by_label(USES.last().unwrap().detail).rect();
        assert!(screen.intersects(last) && actions.iter().all(|button| last.bottom() <= button.top()), "{last:?}, {actions:?}");
        assert_eq!(h.get_by_label("Enable").rect(), actions[2]);
        h.get_by_label("Not now").click();
        h.run();
        assert_eq!(seen.lock().unwrap().starts, 0);
        assert!(h.query_by_label("Enable").is_none());
    }
}

#[test]
fn changed_uses_ask_again() {
    let dir = TempDir::new("changed");
    let (first, _) = FakeFactory::new("fake");
    let (_, registry) = start_gated(vec![first], Some(&dir.0), false, false, &[], false);
    let mut h = dialog(registry);
    h.get_by_label("Enable").click();
    h.run();
    // A newer build of the same extension declares one more thing.
    let (second, seen) = FakeFactory::declaring("fake", &[], None, OTHER_USES);
    let (running, registry) = start_gated(vec![second], Some(&dir.0), false, false, &[], false);
    assert!(running.is_none());
    assert_eq!(registry.status("fake"), Some(&Status::NeedsAcceptance));
    assert_eq!(seen.lock().unwrap().starts, 0);
    let h = dialog(registry);
    h.get_by_label_contains("This extension’s permissions have changed since you last enabled it.");
    h.get_by_label_contains(UseKind::MachineIdent.describe());
}

#[test]
fn not_now_starts_nothing_and_asks_again_next_time() {
    let dir = TempDir::new("not-now");
    let (factory, seen) = FakeFactory::new("fake");
    let (_, registry) = start_gated(vec![factory], Some(&dir.0), false, false, &[], false);
    let mut h = dialog(registry);
    h.get_by_label("Not now").click();
    h.run();
    assert!(h.query_by_label("Enable").is_none(), "the dialog is gone for this run");
    assert_eq!(h.state().status("fake"), Some(&Status::NeedsAcceptance));
    assert_eq!(seen.lock().unwrap().starts, 0);
    assert!(!dir.0.join(FILE_NAME).exists() || !Blocked::load(&dir.0.join(FILE_NAME)).is_blocked("fake"));
    // Deferral by itself leaves the next startup undecided.
    let (again, _) = FakeFactory::new("fake");
    let (running, registry) = start_gated(vec![again], Some(&dir.0), false, false, &[], false);
    assert!(running.is_none() && registry.status("fake") == Some(&Status::NeedsAcceptance));
    // The Plugins window can also enable it in a single action now.
    let mut section = section(std::mem::take(h.state_mut()));
    section.get_by_label(UseKind::Network.describe());
    section.get_by_label("Enable").click();
    section.run();
    assert_eq!(seen.lock().unwrap().starts, 1);
    assert!(section.state_mut().take_started().is_some());
}

#[test]
fn disable_blocks_startup_without_asking_again() {
    let dir = TempDir::new("never");
    let (factory, seen) = FakeFactory::new("fake");
    let (_, registry) = start_gated(vec![factory], Some(&dir.0), false, false, &[], false);
    let mut h = dialog(registry);
    h.get_by_label("Disable").click();
    h.run();
    assert_eq!(h.state().status("fake"), Some(&Status::Blocked));
    assert!(Blocked::load(&dir.0.join(FILE_NAME)).is_blocked("fake"));
    assert!(h.query_by_label("Enable").is_none());
    assert!(Blocked::load(&dir.0.join(FILE_NAME)).accepted_of("fake").is_none());
    let (again, seen2) = FakeFactory::new("fake");
    let (running, registry) = start_gated(vec![again], Some(&dir.0), false, false, &[], false);
    assert!(running.is_none());
    assert_eq!(registry.status("fake"), Some(&Status::Blocked), "blocked, not asked");
    assert_eq!(seen.lock().unwrap().starts + seen2.lock().unwrap().starts, 0);
}

#[test]
fn disabling_withdraws_approval_while_the_running_account_remains_until_restart() {
    let dir = TempDir::new("withdraw");
    let (factory, _) = FakeFactory::new("fake");
    let (running, registry) = start_with(vec![factory], Some(&dir.0), false, false, &[]);
    assert!(running.is_some());
    let mut h = section(registry);
    h.get_by_label("Enabled at version 1.2.3");
    h.get_by_label("Permissions & data use").click();
    h.run();
    h.get_by_label(UseKind::Network.describe());
    h.get_by_label("the fake gateway at fake.example");
    h.get_by_label("Disable").click();
    h.run();
    h.get_by_label_contains("Restart the editor to disable");
    assert_eq!(h.state().status("fake"), Some(&Status::Running), "the running extension is left alone for this session");
    let file = dir.0.join(FILE_NAME);
    assert!(Blocked::load(&file).accepted_of("fake").is_none());
    let (again, seen) = FakeFactory::new("fake");
    let (running, registry) = start_gated(vec![again], Some(&dir.0), false, false, &[], false);
    assert!(running.is_none() && registry.status("fake") == Some(&Status::Blocked));
    assert_eq!(seen.lock().unwrap().starts, 0);
}

#[test]
fn startup_account_attaches_only_after_sign_in_and_can_be_reenabled() {
    let dir = TempDir::new("startup-login");
    let (factory, seen) = FakeFactory::new("example");
    let info = factory.info();
    let (_, mut registry) = start_gated(vec![], Some(&dir.0), false, false, &[], false);
    registry.offer_connection(factory, true);
    assert!(registry.awaiting_login());
    assert!(registry.take_started().is_none());
    registry.disable(0);
    assert!(!registry.slot_taken);
    registry.enable(0);
    assert!(registry.awaiting_login());
    assert_eq!(seen.lock().unwrap().starts, 2);
    let account =
        TestAccount { state: Arc::new(Mutex::new(ProviderState::Ready)), services: Arc::new(le_services::testing::FakeServices::new()) };
    registry.login.as_mut().unwrap().1 = Guarded::new(Box::new(account));
    assert!(!registry.show_startup_login(&egui::Context::default()));
    assert!(registry.take_started().unwrap().online());
    assert!(registry.take_started().is_none());
    assert!(Blocked::load(&dir.0.join(FILE_NAME)).has_accepted(&info));

    let (_, mut next) = start_gated(vec![], Some(&dir.0), false, false, &[], false);
    next.offer_connection(FakeFactory::new("example").0, true);
    assert!(next.awaiting_login());
}

#[test]
fn a_startup_account_stays_disabled_when_the_saved_choices_cannot_be_read() {
    let dir = TempDir::new("startup-login-lost");
    let file = dir.0.join(FILE_NAME);
    let damaged = br#"{"schemaVersion": 1, "blocked": ["exam"#;
    std::fs::write(&file, damaged).unwrap();
    let (factory, seen) = FakeFactory::new("example");
    let (_, mut registry) = start_gated(vec![], Some(&dir.0), false, false, &[], false);
    registry.offer_connection(factory, true);
    assert!(!registry.awaiting_login(), "a lost opt-out must not show the sign-in again");
    assert_eq!(registry.status("example"), Some(&Status::Blocked));
    assert_eq!(seen.lock().unwrap().starts, 0);
    assert_eq!(std::fs::read(&file).unwrap(), damaged, "nothing is written until the user chooses");
    section(registry).get_by_label_contains("could not be read, so this is disabled");

    // The user's own choice is saved, the damaged file is kept, and the next start is normal.
    let (factory, seen) = FakeFactory::new("example");
    let (_, mut registry) = start_gated(vec![], Some(&dir.0), false, false, &[], false);
    registry.offer_connection(factory, true);
    registry.enable(0);
    assert!(registry.awaiting_login());
    assert_eq!(seen.lock().unwrap().starts, 1);
    assert_eq!(std::fs::read(le_core::userfile::unreadable_path(&file, damaged)).unwrap(), damaged);
    let saved = Blocked::load(&file);
    assert!(!saved.is_unknown() && !saved.is_blocked("example"));

    // Another account met in that state is saved as disabled, not forgotten.
    std::fs::write(&file, damaged).unwrap();
    let (_, mut registry) = start_gated(vec![], Some(&dir.0), false, false, &[], false);
    registry.offer_connection(FakeFactory::new("example").0, true);
    registry.offer_connection(FakeFactory::new("other").0, true);
    registry.enable(0);
    assert!(Blocked::load(&file).is_blocked("other"));
}

#[test]
fn a_removed_connection_cannot_be_enabled_again_until_it_is_reinstalled() {
    let dir = TempDir::new("removed-connection");
    let (factory, seen) = FakeFactory::new("fake");
    let (_, mut registry) = start_gated(vec![], Some(&dir.0), false, false, &[], false);
    registry.offer_connection(factory, false);
    registry.forget_connection("fake");
    let h = section(registry);
    h.get_by_label_contains("Removed. Restart the editor");
    assert!(h.query_by_label("Enable").is_none() && h.query_by_label("Disable").is_none());
    assert_eq!(seen.lock().unwrap().starts, 0);
}

#[test]
fn the_acceptance_is_kept_in_the_same_versioned_file_beside_the_block_list() {
    let dir = TempDir::new("file-shape");
    let infos = [ExtensionInfo { id: "a", name: "A", version: "2.0", publisher: "p", description: "d", uses: FAKE_USES }];
    let mut choices = Blocked::accepting(&infos);
    choices.set_blocked("b", true);
    let file = dir.0.join(FILE_NAME);
    choices.save(&file).unwrap();
    let text: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(text["schemaVersion"], EXTENSIONS_VERSION);
    assert_eq!(text["blocked"], serde_json::json!(["b"]));
    assert_eq!(text["accepted"][0]["version"], "2.0");
    assert_eq!(Blocked::load(&file), choices);
    // A file from before acceptance existed accepts nothing.
    std::fs::write(&file, br#"{"schemaVersion": 1, "blocked": ["b"]}"#).unwrap();
    assert!(!Blocked::load(&file).has_accepted(&infos[0]));
    // A newer file accepts nothing, and what it blocked is unknown.
    std::fs::write(&file, br#"{"schemaVersion": 9, "accepted": [{"id": "a", "version": "2.0", "usesHash": "x"}]}"#).unwrap();
    assert_eq!(Blocked::load(&file), Blocked { unknown: true, ..Blocked::default() });
}

#[test]
fn the_serial_and_machine_identifier_go_only_to_an_extension_that_declared_them() {
    const WITH: &[ExtensionUse] =
        &[ExtensionUse { kind: UseKind::InstallSerial, detail: "" }, ExtensionUse { kind: UseKind::MachineIdent, detail: "" }];
    let (declared, seen) = FakeFactory::declaring("declared", &[], None, WITH);
    let (_, _registry) = start_with(vec![declared], None, false, false, &[]);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.install_serial.as_deref(), Some("LE-TEST-SERIAL"));
    let ident = seen.machine_ident.clone().expect("given");
    assert_eq!(ident.len(), 64);
    assert!(!ident.contains("test-machine-secret"));
    let (silent, seen) = FakeFactory::new("silent");
    let (_, _registry) = start_with(vec![silent], None, false, false, &[]);
    let seen = seen.lock().unwrap();
    assert_eq!((seen.install_serial.clone(), seen.machine_ident.clone()), (None, None), "not declared: not given");
}

// --- the whole app, with the fake factory --------------------------------

/// The app drawn for a few frames, as the first window does it.
fn app_with(account: Option<Guarded>, problem: Option<String>) -> Harness<'static, crate::EditorWindow> {
    let ctx = egui::Context::default();
    let mut app = crate::tests::app(&ctx);
    app.screen = crate::Screen::Start;
    if let Some(account) = account {
        app.application.attach(account, &ctx);
    }
    app.project_problem = problem;
    let mut h = crate::test_harness().with_size([1000.0, 700.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, app: &mut crate::EditorWindow| {
            app.frame(ui, None);
        },
        app,
    );
    h.run();
    h
}

const START_SCREEN: &str = "New project from a .bin…";

#[test]
fn a_started_extension_covers_the_editor_while_it_covers() {
    let (factory, _) = FakeFactory::new("fake");
    let (running, registry) = start_with(vec![factory], None, false, false, &[]);
    let h = app_with(running, registry.problem());
    h.get_by_label("Fake extension cover");
    assert!(h.query_by_label(START_SCREEN).is_none(), "no editor or start screen under the cover");
}

#[test]
fn the_extensions_detector_is_offered_only_while_it_does_not_cover_the_editor() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let covers = Arc::new(AtomicBool::new(true));
    let (detector, state) = FakeDetector::new(Ok(Default::default()));
    let extension = DetectingExtension { detector: Some(detector), covers: covers.clone() };
    let mut h = app_with(Some(Guarded::new(Box::new(extension))), None);
    h.get_by_label("Detecting cover");
    assert_eq!(h.state().plugins.detector_name(), None, "covered: no detector, so no run can start");
    // Even a press that was queued before the cover came down starts nothing.
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    s.plugins.detect_maps(&ctx, &s.grid, None);
    assert_eq!(state.lock().unwrap().calls, 0);

    covers.store(false, Ordering::SeqCst);
    h.run();
    assert_eq!(h.state().plugins.detector_name(), Some("Fake detection"), "open: the detector is offered");
    assert_eq!(h.state().maps.detect_name, None, "but the button needs a project");

    covers.store(true, Ordering::SeqCst);
    h.run();
    assert_eq!(h.state().plugins.detector_name(), None, "covered again");
}

#[test]
fn an_extension_without_a_detector_and_no_extension_at_all_offer_no_detection() {
    let covers = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let h = app_with(Some(Guarded::new(Box::new(DetectingExtension { detector: None, covers }))), None);
    assert_eq!(h.state().plugins.detector_name(), None);
    assert_eq!(h.state().maps.detect_name, None);
    let h = app_with(None, None);
    assert_eq!(h.state().plugins.detector_name(), None);
    assert_eq!(h.state().maps.detect_name, None);
}

#[test]
fn with_a_blocked_extension_the_start_screen_is_drawn() {
    let dir = TempDir::new("app-blocked");
    let mut blocked = Blocked::default();
    blocked.set_blocked("fake", true);
    blocked.save(&dir.0.join(FILE_NAME)).unwrap();
    let (factory, seen) = FakeFactory::new("fake");
    let (running, registry) = start_with(vec![factory], Some(&dir.0), false, false, &[]);
    let h = app_with(running, registry.problem());
    h.get_by_label(START_SCREEN);
    assert!(h.query_by_label("Fake extension cover").is_none());
    assert_eq!(seen.lock().unwrap().starts, 0);
}

#[test]
fn an_extension_that_fails_to_start_leaves_a_usable_app_that_says_why() {
    let (factory, _) = FakeFactory::with("fake", &[], Some("the keyring is locked"));
    let (running, registry) = start_with(vec![factory], None, false, false, &[]);
    assert!(running.is_none());
    let h = app_with(running, registry.problem());
    h.get_by_label(START_SCREEN);
    h.get_by_label_contains("Fake did not start: the keyring is locked. LlandowEditor is running without it.");
    assert!(!h.state().application.has_account());
}

// --- the command line ------------------------------------------------------

fn argv(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

#[test]
fn options_an_extension_declared_are_accepted_and_forwarded() {
    let args = crate::parse_args(argv(&["--fake-gateway", "http://127.0.0.1:1", "ecu.bin", "--no-vsync"]), &["--fake-gateway"]).unwrap();
    assert_eq!(args.extension_options, vec![("--fake-gateway".to_string(), "http://127.0.0.1:1".to_string())]);
    assert_eq!(args.path.as_deref(), Some("ecu.bin"));
    assert!(!args.vsync);
    // The factory gets exactly its own, through the host context.
    let (factory, seen) = FakeFactory::with("fake", &["--fake-gateway"], None);
    let _ = start_with(vec![factory], None, false, false, &args.extension_options);
    assert_eq!(seen.lock().unwrap().options, args.extension_options);
    // A flag given twice: the last one wins.
    let args = crate::parse_args(argv(&["--fake-gateway", "a", "--fake-gateway", "b"]), &["--fake-gateway"]).unwrap();
    assert_eq!(args.extension_options, vec![("--fake-gateway".to_string(), "b".to_string())]);
}

#[test]
fn options_nobody_declared_are_rejected() {
    for flag in ["--fake-gateway", "--dev-gateway", "--dev-credentials", "--bogus"] {
        let err = crate::parse_args(argv(&[flag, "x"]), &[]).err().unwrap_or_else(|| panic!("{flag} was accepted"));
        assert_eq!(err, format!("unknown option: {flag}"));
    }
    // Declared by an extension, so not by another one's flag.
    assert!(crate::parse_args(argv(&["--other", "x"]), &["--fake-gateway"]).is_err());
    // A declared option needs its value.
    let err = crate::parse_args(argv(&["--fake-gateway"]), &["--fake-gateway"]).err().unwrap();
    assert_eq!(err, "--fake-gateway needs a value");
}

#[test]
fn the_editor_s_own_development_options_need_a_dev_tools_build() {
    for flag in ["--ungated", "--bench"] {
        let parsed = crate::parse_args(argv(&[flag, "out.json"]), &[]);
        if cfg!(feature = "dev-tools") {
            assert!(parsed.is_ok(), "{flag}");
        } else {
            assert_eq!(parsed.err().unwrap(), format!("{flag} is a development option and is not part of this build"));
        }
    }
}

// --- an extension that panics --------------------------------------------------

/// An extension that panics in the call named by `at` ("begin_frame", "covers",
/// "show_cover", "online", "services", "status_bar", "about_line",
/// "map_detector", "provide"), and counts every call it gets.
struct Boom {
    at: &'static str,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

impl Boom {
    fn hit(&self, at: &str) {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.at == at {
            panic!("boom in {at}");
        }
    }
}

impl Extension for Boom {
    fn name(&self) -> &str {
        "Boomer"
    }
    fn begin_frame(&mut self) {
        self.hit("begin_frame");
    }
    fn covers(&self) -> bool {
        self.hit("covers");
        true
    }
    fn show_cover(&mut self, ui: &mut egui::Ui) {
        self.hit("show_cover");
        ui.heading("Boom cover");
    }
    fn online(&self) -> bool {
        self.hit("online");
        true
    }
    fn services(&self) -> Services {
        self.hit("services");
        Arc::new(le_services::testing::FakeServices::default())
    }
    fn status_bar(&mut self, _ui: &mut egui::Ui) {
        self.hit("status_bar");
    }
    fn about_line(&self) -> Option<String> {
        self.hit("about_line");
        Some("Boomer line".into())
    }
    fn map_detector(&self) -> Option<Arc<dyn le_services::detect::MapDetector>> {
        self.hit("map_detector");
        None
    }
    fn provide(&self, _registry: &mut ServiceRegistry) {
        self.hit("provide");
    }
}

const NOTE: &str = "Boomer stopped after an internal error; the editor carries on without it. Restart to try again.";

fn boom(at: &'static str) -> (Guarded, Arc<std::sync::atomic::AtomicUsize>) {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    (Guarded::new(Box::new(Boom { at, calls: calls.clone() })), calls)
}

#[test]
fn a_panic_in_any_call_stops_the_extension_for_good_and_says_so_once() {
    // The panic message goes to stderr as usual; the tests only look at what the guard does.
    let ctx = egui::Context::default();
    for at in ["begin_frame", "covers", "show_cover", "online", "services", "status_bar", "about_line", "map_detector", "provide"] {
        let (mut g, calls) = boom(at);
        assert!(g.stopped().is_none() && g.take_report().is_none(), "{at}: running");
        let ui_calls = |g: &mut Guarded| {
            let mut out = (false, false, None, None, 0usize);
            g.begin_frame();
            out.0 = g.covers();
            out.1 = g.online();
            out.2 = g.about_line();
            out.3 = g.map_detector().map(|d| d.info().id);
            let _ = g.services();
            let _ = g.provide();
            let mut full = ctx.run_ui(Default::default(), |ui| {
                g.show_cover(ui);
                g.status_bar(ui);
            });
            full.textures_delta.clear();
            out.4 = 1;
            out
        };
        let _ = ui_calls(&mut g);
        assert_eq!(g.stopped().as_deref(), Some(NOTE), "{at}");
        assert_eq!(g.take_report().as_deref(), Some(NOTE), "{at}: said once");
        assert!(g.take_report().is_none(), "{at}: and not again");
        // From now on: no cover, offline, nothing offered, and the extension is never called again.
        let before = calls.load(std::sync::atomic::Ordering::SeqCst);
        let out = ui_calls(&mut g);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), before, "{at}: not called after it stopped");
        assert_eq!((out.0, out.1, out.2, out.3), (false, false, None, None), "{at}");
        assert!(g.provide().is_empty(), "{at}");
        assert_eq!(
            g.services().lookup_vin("WVWZZZ1JZXW000001"),
            le_services::vin::VinLookup::Unavailable { detail: "the online extension is not running".into() },
            "{at}"
        );
    }
}

#[test]
fn a_well_behaved_extension_is_untouched_by_the_guard() {
    let mut g = Guarded::new(Box::new(FakeExtension));
    assert!(g.covers() && !g.online());
    g.begin_frame();
    assert!(g.stopped().is_none() && g.take_report().is_none());
}

#[test]
fn a_factory_that_panics_while_starting_is_an_extension_that_did_not_start() {
    struct Bad;
    impl ExtensionFactory for Bad {
        fn info(&self) -> ExtensionInfo {
            ExtensionInfo { id: "bad", name: "Bad", version: "1", publisher: "x", description: "y", uses: &[] }
        }
        fn start(&self, _host: &HostContext) -> Result<Box<dyn Extension>, String> {
            panic!("start blew up");
        }
    }
    let (running, registry) = start_with(vec![Box::new(Bad)], None, false, false, &[]);
    assert!(running.is_none());
    let problem = registry.problem().unwrap();
    assert!(problem.contains("Bad did not start") && problem.contains("an internal error stopped it"), "{problem}");
    let h = app_with(running, registry.problem());
    h.get_by_label(START_SCREEN);
}

#[test]
fn the_app_keeps_running_when_the_extension_panics_and_says_so_once() {
    let (g, calls) = boom("covers");
    let mut h = app_with(Some(g), None);
    // The cover panicked on its first question, so there is no cover: the editor shows.
    h.get_by_label(START_SCREEN);
    assert!(h.query_by_label("Boom cover").is_none());
    h.get_by_label_contains(NOTE);
    assert_eq!(h.state().extension_note.as_deref(), Some(NOTE));
    let after_first = calls.load(std::sync::atomic::Ordering::SeqCst);
    h.run();
    h.run();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), after_first, "not asked again");
    assert_eq!(h.query_all_by_label_contains(NOTE).count(), 1, "one note");
    assert!(!h.state().online());
}

#[test]
fn a_stopped_extension_is_listed_in_the_plugins_window_with_its_note() {
    let (factory, _) = FakeFactory::new("fake");
    let dir = TempDir::new("stopped-list");
    let (running, registry) = start_with(vec![factory], Some(&dir.0), false, false, &[]);
    let g = running.unwrap();
    // The fake extension is replaced by one that panics under the same note.
    g.fail();
    assert!(g.stopped().is_some());
    assert_eq!(registry.stopped("fake"), g.stopped(), "the registry shares the guard's note");
    let h = section(registry);
    h.get_by_label_contains("stopped after an internal error");
}

// --- the services on offer ------------------------------------------------------

/// An extension that offers one of each kind of service, and a detector.
struct Providing {
    detector: Arc<FakeDetector>,
    adds_detector: bool,
}

impl Extension for Providing {
    fn name(&self) -> &str {
        "Providing"
    }
    fn begin_frame(&mut self) {}
    fn covers(&self) -> bool {
        false
    }
    fn show_cover(&mut self, _ui: &mut egui::Ui) {}
    fn online(&self) -> bool {
        false
    }
    fn services(&self) -> Services {
        Arc::new(le_services::testing::FakeServices::default())
    }
    fn status_bar(&mut self, _ui: &mut egui::Ui) {}
    fn about_line(&self) -> Option<String> {
        None
    }
    fn map_detector(&self) -> Option<Arc<dyn le_services::detect::MapDetector>> {
        Some(self.detector.clone())
    }
    fn provide(&self, registry: &mut ServiceRegistry) {
        use le_services::testing::{FakeChecksum, FakeFileConverter, FakeIdentifier, FakeMapConverter};
        use le_services::{ProviderInfo, ProviderSource};
        let info =
            |id: &str| ProviderInfo { id: id.into(), name: id.into(), version: "1".into(), source: ProviderSource::Extension, contract: 1 };
        registry.add_checksum(info("fake-sum"), Arc::new(FakeChecksum::new("fake-sum", 2))).unwrap();
        registry.add_identifier(info("fake-who"), Arc::new(FakeIdentifier { answer: Ok(None), contract: 1 })).unwrap();
        registry.add_file_converter(info("fake-file"), Arc::new(FakeFileConverter::new(&["fk"], true))).unwrap();
        registry.add_map_converter(info("fake-map"), Arc::new(FakeMapConverter::new(&["fm"], true))).unwrap();
        if self.adds_detector {
            registry.add_detector(info("own-detector"), self.detector.clone()).unwrap();
        }
    }
}

#[test]
fn the_registry_tracks_enabled_plugins_and_running_extensions() {
    let (detector, _) = FakeDetector::new(Ok(Default::default()));
    let ext = Providing { detector, adds_detector: false };
    let mut h = app_with(Some(Guarded::new(Box::new(ext))), None);

    // A plugins folder with the sum16 example, scanned and checked.
    let dir = TempDir::new("registry");
    le_ext::examples::install(&dir.0.join("plugins"), &["sum16-checksum"]).unwrap();
    {
        let app = h.state_mut();
        app.plugins = crate::services::plugins::PluginsWindow::with_paths(
            dir.0.join("plugins"),
            None,
            Some(dir.0.join("grants.json")),
            le_ext::Limits::default(),
        );
        app.plugins.rescan();
        app.plugins.finish_checks();
    }
    h.run();
    let ids = |h: &Harness<'static, crate::EditorWindow>| {
        let r = h.state().plugins.services();
        let mut ids: Vec<String> = r.providers().into_iter().map(|p| p.1.id.clone()).collect();
        ids.sort();
        ids
    };
    // Disabled: only the extension's services (its detector is added from map_detector()).
    assert_eq!(ids(&h), vec!["fake-detector", "fake-file", "fake-map", "fake-sum", "fake-who"]);
    assert!(h.state().plugins.services_left_out().iter().any(|u| u.provider.id == "sum16-checksum/sum16" && u.reason.contains("disabled")));
    // A checksum block that names its method is told the same, not that the plugin is gone.
    let why = h.state().plugins.services().checksum_unusable("sum16-checksum/sum16").unwrap();
    assert!(why.contains("disabled") && !why.contains("missing"), "{why}");

    // The extension's own services are listed with kind, contract, state and where they are used.
    let lines = h.state().plugins.providers().extension_lines();
    assert!(lines.contains(&"Checksum method: fake-sum (contract 1), ready. Used in: Checksums window.".to_string()), "{lines:?}");
    assert!(lines.contains(&"File converter: fake-file (contract 1), ready. Used in: New project and import.".to_string()), "{lines:?}");
    assert!(lines.contains(&"Map detector: Fake detection (contract 1), ready. Used in: Find maps.".to_string()), "{lines:?}");

    // Enabled: the plugin's checksum service joins them, and works.
    h.state_mut().plugins.grant_everything();
    assert!(ids(&h).contains(&"sum16-checksum/sum16".to_string()));
    assert!(h.state().plugins.services_left_out().is_empty());
    let routines = h.state().plugins.services().checksum_registry();
    assert!(routines.methods().iter().any(|m| m.id == "sum16-checksum/sum16" && m.storage_bytes == 2));
    assert!(routines.methods().iter().any(|m| m.id == "fake-sum"));

    // The extension stops: its services go, the plugin's stay.
    h.state().application.account().unwrap().fail();
    h.run();
    assert_eq!(ids(&h), vec!["sum16-checksum/sum16".to_string()]);
    assert_eq!(
        h.state().extension_note.as_deref(),
        Some("Providing stopped after an internal error; the editor carries on without it. Restart to try again.")
    );
}

#[test]
fn an_extension_that_adds_its_own_detector_is_not_given_a_second_one() {
    let (detector, _) = FakeDetector::new(Ok(Default::default()));
    let g = Guarded::new(Box::new(Providing { detector, adds_detector: true }));
    let r = g.provide();
    assert_eq!(r.detectors().len(), 1);
    assert_eq!(r.detectors()[0].0.id, "own-detector");
}
