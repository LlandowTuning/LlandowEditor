//! The editor's flows that use a service from the registry (a plugin or a
//! compiled-in extension) exactly as they use a built-in one: file converters
//! for new projects and imports, map converters, local identification,
//! detectors, and the Plugins window's account of all of it.
//!
//! The fakes are those of `le_services::testing` and small scripted ones here;
//! the real example plugins are used where the other tests use them. Nothing
//! here uses the network or the operating system's credential store.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use le_services::{
    ConvertedElement, ConvertedFile, ConverterInfo, FileConverter, ProviderInfo, ProviderSource, ProviderState, ServiceRegistry,
};

mod file_provider;
mod map_provider;

use crate::EditorWindow;
use crate::services::extensions::tests::TempDir;
use crate::tests::{PATIENCE, settled, wait_until};

pub(crate) fn extension(id: &str, name: &str) -> ProviderInfo {
    ProviderInfo { id: id.into(), name: name.into(), version: "1.5".into(), source: ProviderSource::Extension, contract: 1 }
}

/// The app with a projects folder in `dir` and `registry` offered as an extension's services.
pub(crate) fn app_offering(dir: &TempDir, registry: ServiceRegistry) -> Harness<'static, EditorWindow> {
    let ctx = egui::Context::default();
    let mut app = crate::tests::app(&ctx);
    app.screen = crate::Screen::Start;
    let projects = dir.0.join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    app.settings.projects_root = Some(projects);
    app.plugins.provide_for_test(registry);
    let mut h = crate::test_harness().with_size([1100.0, 800.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, app: &mut EditorWindow| {
            app.frame(ui, None);
        },
        app,
    );
    // The library scan is asynchronous and may outlast the harness's
    // initial repaint budget when other UI tests are running in parallel.
    h.step();
    if let Some(browser) = h.state_mut().browser.as_mut() {
        browser.wait_for_refresh();
    }
    settled(&mut h);
    h
}

/// Keep drawing frames until `done` holds.
pub(crate) fn until(h: &mut Harness<'static, EditorWindow>, what: &str, done: impl Fn(&EditorWindow) -> bool) {
    let start = std::time::Instant::now();
    while start.elapsed() < PATIENCE {
        h.step();
        if done(h.state()) {
            h.step();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!(
        "never happened: {what}; problem: {:?}; incoming: {}; dialog: {}",
        problem(h.state()),
        h.state().tools.incoming.is_some(),
        h.state().tools.new_project.is_some()
    );
}

/// The problem shown where the user is looking: the browser or the start window.
pub(crate) fn problem(app: &EditorWindow) -> Option<String> {
    app.browser.as_ref().and_then(|b| b.problem.clone()).or_else(|| app.project_problem.clone())
}

pub(crate) fn projects_in(dir: &TempDir) -> Vec<PathBuf> {
    std::fs::read_dir(dir.0.join("projects")).unwrap().map(|e| e.unwrap().path()).collect()
}

/// A file converter that does what the test says.
pub(crate) struct Scripted {
    pub extension: &'static str,
    pub title: &'static str,
    pub accepts: bool,
    pub result: Result<Vec<(&'static str, Vec<u8>)>, String>,
    pub notes: Vec<String>,
}

impl Scripted {
    pub fn new(title: &'static str, result: Result<Vec<(&'static str, Vec<u8>)>, String>) -> Self {
        Scripted { extension: "scr", title, accepts: true, result, notes: Vec::new() }
    }
}

impl FileConverter for Scripted {
    fn info(&self) -> ConverterInfo {
        ConverterInfo {
            name: self.title.into(),
            extensions: vec![self.extension.into()],
            description: format!("{} reads .{} files", self.title, self.extension),
            contract: 1,
        }
    }

    fn recognises(&self, _name: &str, head: &[u8]) -> bool {
        self.accepts && head.starts_with(b"SCRIPT")
    }

    fn convert(&self, _name: &str, _bytes: &[u8]) -> Result<ConvertedFile, String> {
        self.result.clone().map(|els| ConvertedFile {
            elements: els.into_iter().map(|(n, b)| ConvertedElement { name: n.into(), base_address: None, bytes: b }).collect(),
            notes: self.notes.clone(),
        })
    }
}

pub(crate) fn write(dir: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let p = dir.0.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

fn registry_of(converters: Vec<(ProviderInfo, Scripted)>) -> ServiceRegistry {
    let mut r = ServiceRegistry::new();
    for (info, c) in converters {
        r.add_file_converter(info, Arc::new(c)).unwrap();
    }
    r
}

fn image(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(7).wrapping_add(seed)).collect()
}

fn press_create(h: &mut Harness<'static, EditorWindow>) {
    until(h, "the New project form", |a| a.tools.new_project.is_some());
    // Identification has nothing to ask in a test: the form opens at once or after "Don't wait".
    settled(h);
    if h.query_by_label("Don't wait: fill in by hand").is_some() {
        h.get_by_label("Don't wait: fill in by hand").click();
        settled(h);
    }
    h.get_by_label("Create").click();
}

fn click_create(h: &mut Harness<'static, EditorWindow>) {
    press_create(h);
    until(h, "the project to open", |a| a.project.is_some());
}

fn attachments(app: &EditorWindow) -> Vec<le_core::project::attachments::Attachment> {
    app.project.as_ref().unwrap().attachments().unwrap()
}

// ---- Explicit file imports ---------------------------------------------------------

pub(crate) fn proposal(element: &str, bytes: Vec<u8>) -> le_services::project_import::Proposal {
    use le_services::project_import::{Image, Proposal};
    let image =
        Image { index: 0, offset: None, sha256: le_core::project::fsio::sha256_hex(&bytes), bytes, layout: None, placements: Vec::new() };
    Proposal { element: element.into(), images: vec![image], ..Default::default() }
}

pub(crate) fn account_for_import(app: &EditorWindow) -> (Arc<le_services::testing::FakeServices>, Arc<std::sync::Mutex<ProviderState>>) {
    use crate::services::extensions::{Guarded, tests::TestAccount};
    let (fake, services) = le_services::testing::FakeServices::new().shared();
    let state = Arc::new(std::sync::Mutex::new(ProviderState::Ready));
    let account = TestAccount { state: state.clone(), services };
    app.application.attach(Guarded::new(Box::new(account)), &app.ctx);
    (fake, state)
}

/// A single image for a new project goes for review and continues on its own.
/// Versions, chip pairs and groups wait for the clicks.
pub(crate) fn approve_project(h: &mut Harness<'static, EditorWindow>) {
    settled(h);
    if h.query_by_label("Scan").is_some() {
        h.get_by_label("Scan").click();
    }
    until(h, "review the returned image", |a| {
        a.tools.incoming.as_ref().is_some_and(|i| i.ready()) || a.tools.new_project.is_some() || a.tools.import_wizard.is_some()
    });
    settled(h);
    if h.query_by_label("Continue").is_some() {
        h.get_by_label("Continue").click();
        settled(h);
    }
}

#[test]
fn project_import_refuses_unrecognised_files_without_falling_back_to_raw_bytes() {
    let dir = TempDir::new("import-unrecognised");
    let registry = registry_of(vec![(extension("reader", "Script reader"), Scripted::new("Script reader", Err("must not run".into())))]);
    let mut h = app_offering(&dir, registry);
    for file in [write(&dir, "bad.scr", b"invalid"), write(&dir, "x.hexdump", b"DE AD BE EF\n")] {
        h.state_mut().new_project_from(file);
        until(&mut h, "no converter", |app| app.tools.incoming.is_none());
        assert!(problem(h.state()).is_some_and(|m| m.contains("No ready file converter")));
        assert!(h.state().tools.new_project.is_none());
        assert!(projects_in(&dir).is_empty());
    }
}

/// Keep drawing frames until the review has stopped showing a progress spinner, then let the frame
/// settle. A bare `run()` panics after four frames, which a busy machine can reach while the
/// background probe or build is still working.
fn settle(h: &mut Harness<'static, EditorWindow>) {
    let deadline = std::time::Instant::now() + PATIENCE;
    loop {
        h.step();
        let busy = ["Checking file converters", "Preparing the native project", "Converting"]
            .into_iter()
            .any(|label| h.query_by_label_contains(label).is_some());
        if !busy {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "the review never finished working: {:?}", problem(h.state()));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    settled(h);
}

fn wait_for_converter(h: &mut Harness<'static, EditorWindow>, label: &str) {
    wait_until(h, label, |h| h.query_by_label(label).is_some());
}

#[test]
fn project_import_can_choose_an_independent_provider_and_finish_after_account_signout() {
    let dir = TempDir::new("choose-plugin");
    let mut registry = registry_of(vec![
        (extension("first", "First"), Scripted::new("First", Err("wrong converter".into()))),
        (extension("ignored", "Ignored"), Scripted::new("Ignored", Err("not ready".into()))),
        (extension("second", "Second"), Scripted::new("Second", Ok(vec![("Flash", image(64, 9))]))),
    ]);
    registry.set_state("ignored", ProviderState::NeedsSignIn { message: "Offline".into() });
    let mut h = app_offering(&dir, registry);
    let (calls, account) = account_for_import(h.state());
    h.state_mut().new_project_from(write(&dir, "other.bin", b"SCRIPT test"));
    wait_for_converter(&mut h, "extension Second 1.5");
    h.get_by_label("Llandow Tuning");
    h.get_by_label("extension First 1.5");
    assert!(h.query_by_label("extension Ignored 1.5").is_none());
    h.get_by_label("extension Second 1.5").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Convert").click();
    until(&mut h, "converted file", |app| app.tools.incoming.as_ref().is_some_and(|i| i.ready()));
    crate::tests::settled(&mut h);
    h.get_by_label("Continue").click();
    until(&mut h, "preview", |app| app.tools.new_project.is_some());
    *account.lock().unwrap() = ProviderState::NeedsSignIn { message: "signed out".into() };
    click_create(&mut h);
    assert_eq!(h.state().project.as_ref().unwrap().original(0).unwrap(), image(64, 9));
    assert_eq!(attachments(h.state())[0].conversion.as_ref().unwrap().provider.id, "second");
    assert_eq!(calls.count("import project"), 0);
    assert_eq!(calls.count("identify"), 0);
}

#[test]
fn project_import_ols_requires_the_native_project_extension_even_with_a_matching_converter() {
    let dir = TempDir::new("native-only");
    let mut reader = Scripted::new("Catch all", Ok(vec![("flash", image(64, 2))]));
    reader.extension = "ols";
    let mut h = app_offering(&dir, registry_of(vec![(extension("all", "Catch all"), reader)]));
    for account in [false, true] {
        let services = account.then(|| account_for_import(h.state()));
        h.state_mut().drop_file(write(&dir, "test.OLS", b"SCRIPT test"));
        crate::tests::settled(&mut h);
        assert!(problem(h.state()).is_some_and(|s| s.contains("native WinOLS project")));
        assert!(h.state().tools.incoming.is_none() && h.state().tools.new_project.is_none());
        if let Some((calls, _)) = services {
            assert_eq!(calls.count("import project"), 0);
        }
    }
    assert!(projects_in(&dir).is_empty());
}

#[test]
fn project_import_offline_multi_image_and_failed_conversion_are_reviewed_before_any_change() {
    let dir = TempDir::new("multi-image");
    let mut h = app_offering(
        &dir,
        registry_of(vec![
            (extension("first", "First"), Scripted::new("First", Err("broken payload".into()))),
            (extension("second", "Second"), Scripted::new("Second", Ok(vec![("One", image(64, 1)), ("Two", image(64, 2))]))),
        ]),
    );
    let file = write(&dir, "two.scr", b"SCRIPT example");
    h.state_mut().drop_file(file.clone());
    wait_for_converter(&mut h, "Convert");
    h.get_by_label("Convert").click();
    until(&mut h, "failed plugin", |app| app.tools.incoming.is_none());
    assert!(problem(h.state()).unwrap().contains("broken payload"));
    assert!(projects_in(&dir).is_empty());
    h.state_mut().drop_file(file);
    wait_for_converter(&mut h, "Convert");
    h.get_by_label("extension Second 1.5").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Convert").click();
    until(&mut h, "two images", |app| app.tools.incoming.as_ref().is_some_and(|i| i.ready()));
    crate::tests::settled(&mut h);
    assert!(h.get_by_label("Continue").accesskit_node().is_disabled());
    h.get_by_label_contains("two.scr · Two").click();
    crate::tests::settled(&mut h);
    for label in ["Add two.scr · One as a child", "I reviewed the selections, omissions and warnings", "Continue"] {
        h.get_by_label(label).click();
        crate::tests::settled(&mut h);
    }
    click_create(&mut h);
    let p = h.state().project.as_ref().unwrap();
    assert_eq!(p.original(0).unwrap(), image(64, 2));
    assert_eq!(p.verify_versions().unwrap(), 2);
    assert_eq!(attachments(h.state()).len(), 1);
}

#[test]
fn project_import_with_the_extension_sends_one_image_for_review_without_a_click_and_signout_creates_nothing() {
    let dir = TempDir::new("import-cancel");
    let mut h = app_offering(&dir, ServiceRegistry::new());
    let (service, state) = account_for_import(h.state());
    let source = image(512, 1);
    let path = write(&dir, "stock.bin", &source);
    service.project_imports.lock().unwrap().push(Ok(proposal("image", source)));
    h.state_mut().drop_file(path.clone());
    until(&mut h, "the new project screen", |a| a.tools.new_project.is_some());
    assert!(h.state().tools.incoming.is_none());
    assert_eq!(service.count("import project"), 1);
    assert!(h.query_by_label("Scan").is_none());
    let blocked = write(&dir, "unavailable", b"occupied");
    h.state_mut().tools.new_project.as_mut().unwrap().destination = Some(blocked.join("stock.ltproj"));
    press_create(&mut h);
    crate::tests::settled(&mut h);
    assert!(h.state().tools.new_project.as_ref().unwrap().creation_problem.is_some());
    *state.lock().unwrap() = ProviderState::NeedsSignIn { message: "signed out".into() };
    crate::tests::settled(&mut h);
    assert!(h.state().tools.new_project.is_none());
    assert!(projects_in(&dir).is_empty());
}

#[test]
fn project_import_without_the_extension_reads_raw_and_hex_images_locally() {
    let dir = TempDir::new("import-local");
    let mut h = app_offering(&dir, ServiceRegistry::new());
    let source = image(512, 4);
    let raw = write(&dir, "stock.bin", &source);
    h.state_mut().drop_file(raw);
    until(&mut h, "the new project screen", |a| a.tools.new_project.is_some());
    click_create(&mut h);
    assert_eq!(h.state().project.as_ref().unwrap().original(0).unwrap(), source);
    let provider = attachments(h.state())[0].conversion.as_ref().unwrap().provider.clone();
    assert_eq!(provider.id, "built-in/images");
    assert_eq!(provider.source, le_core::provenance::BUILT_IN);
    h.state_mut().close_project();
    crate::tests::settled(&mut h);

    // Two records with a gap: the gap is filled and the layout is kept for export.
    let hex = b":0400000001020304F2\n:02000800AABB91\n:00000001FF\n";
    h.state_mut().drop_file(write(&dir, "sparse.hex", hex));
    until(&mut h, "the new project screen", |a| a.tools.new_project.is_some());
    click_create(&mut h);
    let p = h.state().project.as_ref().unwrap();
    assert_eq!(p.original(0).unwrap(), [1, 2, 3, 4, 0xFF, 0xFF, 0xFF, 0xFF, 0xAA, 0xBB]);
    assert!(p.working_layout(0).is_some_and(|l| l.blocks.len() == 2));
}

#[test]
fn project_import_keeps_the_reviewed_snapshot_through_creation() {
    let dir = TempDir::new("import-original");
    let mut h = app_offering(&dir, ServiceRegistry::new());
    let (service, _) = account_for_import(h.state());
    let source = image(512, 3);
    let file = write(&dir, "stock.bin", &source);
    service.project_imports.lock().unwrap().push(Ok(proposal("image", source.clone())));
    h.state_mut().drop_file(file.clone());
    approve_project(&mut h);
    assert!(projects_in(&dir).is_empty());
    std::fs::write(&file, b"changed while reviewing").unwrap();
    click_create(&mut h);
    assert_eq!(service.count("import project"), 1);
    let project = h.state().project.as_ref().unwrap();
    assert_eq!(project.original(0).unwrap(), source);
    let a = attachments(h.state()).remove(0);
    assert_eq!(a.conversion.as_ref().unwrap().provider.id, "account-service");
    assert_eq!(std::fs::read(project.attachment_path(&a).unwrap()).unwrap(), source);
}

#[test]
fn project_import_rebuilds_two_children_and_selected_maps_and_verifies_reopened_images() {
    use crate::services::converting::Purpose;
    use le_core::{
        maps::{MapDef, Origin, Pack},
        project::Project,
    };
    let dir = TempDir::new("rebuild-group");
    let mut h = app_offering(&dir, ServiceRegistry::new());
    let (service, _) = account_for_import(h.state());
    let stock = image(2048, 1);
    let stock_path = write(&dir, "stock.bin", &stock);
    let original = Project::create(&dir.0.join("fixture.ltproj"), "fixture", stock.clone()).unwrap();
    let mut pack = Pack::new("Driver wish", Origin::User);
    pack.maps.push(MapDef::new("Torque", &original.active_element().element_id, 64, 4, 1, le_core::DataMode::U8));
    let definition = le_core::ltdef::export(original.manifest(), None, &pack, None).unwrap().into_bytes();
    let maps = write(&dir, "stock.ltdef", &definition);
    let mut result = proposal("image", stock.clone());
    let mut paths = Vec::new();
    for n in 1..=2 {
        let bytes = image(2048, n + 1);
        paths.push(write(&dir, &format!("stage{n}.bin"), &bytes));
        let mut child = proposal("image", bytes).images.remove(0);
        child.index = n as usize;
        result.images.push(child);
    }
    result.metadata.insert("maker".into(), "Workshop".into());
    // A chooser can put a modified file first. The review must let the
    // operator select the actual map target before the job is submitted.
    paths.insert(1, stock_path.clone());
    paths.insert(1, maps.clone());
    service.project_imports.lock().unwrap().push(Ok(result));
    let purpose = Purpose::New { root: dir.0.join("projects"), destination: None, chips: None };
    h.state_mut().begin_incoming(paths, purpose);
    settle(&mut h);
    assert!(h.get_by_label("Scan").accesskit_node().is_disabled());
    h.get_by_label_contains("stock.bin").click();
    settle(&mut h);
    h.get_by_label("Scan").click();
    until(&mut h, "review the grouped images", |a| a.tools.incoming.as_ref().is_some_and(|i| i.ready()));
    settle(&mut h);
    for label in [
        "Add stage1.bin as a child",
        "Add stage2.bin as a child",
        "Include the local LTDef in this new project",
        "I reviewed the selections, omissions and warnings",
        "Continue",
    ] {
        h.get_by_label(label).click();
        settle(&mut h);
    }
    assert!(projects_in(&dir).is_empty());
    std::fs::write(maps, b"changed during review").unwrap();
    click_create(&mut h);
    let path = h.state().project.as_ref().unwrap().root().to_owned();
    drop(h);
    let p = Project::open(&path).unwrap();
    assert_eq!(p.original(0).unwrap(), stock);
    assert_eq!(std::fs::read(stock_path).unwrap(), stock);
    assert_eq!(p.versions().versions.len(), 3);
    for n in 1..=2 {
        let v = p.versions().versions.iter().find(|v| v.name == format!("stage{n}.bin")).unwrap();
        assert_eq!(p.version_bytes(&v.version_id, 0).unwrap().as_slice(), image(2048, n + 1));
    }
    let saved = &p.pack(&pack.pack_id).unwrap().maps[0];
    let held = p.attachments().unwrap().into_iter().find(|a| a.is_map_list()).unwrap();
    assert_eq!(held.pack_id.as_deref(), Some(pack.pack_id.as_str()));
    assert_eq!(std::fs::read(p.attachment_path(&held).unwrap()).unwrap(), definition);
    assert_eq!(saved.name, "Torque");
    assert_eq!(saved.element_id, p.active_element().element_id);
    assert_eq!(p.manifest().properties["source.maker"], "Workshop");
}

#[test]
fn version_import_rejects_wrong_element_or_image_and_leaves_the_working_copy_alone() {
    let dir = TempDir::new("import-version");
    let mut h = app_offering(&dir, ServiceRegistry::new());
    open_project(&mut h, &dir);
    let (service, _) = account_for_import(h.state());
    let element = h.state().project.as_ref().unwrap().active_element().element_id.clone();
    let file = write(&dir, "tuned.bin", &image(4096, 2));
    for bad in [proposal("wrong", image(4096, 2)), proposal(&element, image(4096, 4))] {
        service.project_imports.lock().unwrap().push(Ok(bad));
        h.state_mut().start_import(file.clone());
        crate::tests::settled(&mut h);
        until(&mut h, "invalid input refused", |a| a.tools.incoming.is_none());
        assert!(h.state().tools.import_wizard.is_none());
        let project = h.state().project.as_ref().unwrap();
        assert_eq!(project.versions().versions.len(), 1);
        assert_eq!(project.working(0).unwrap(), image(4096, 5));
        assert!(attachments(h.state()).is_empty());
    }
}

#[test]
fn version_import_waits_for_final_confirmation_then_keeps_the_verified_source() {
    let dir = TempDir::new("import-confirm");
    let mut h = app_offering(&dir, ServiceRegistry::new());
    open_project(&mut h, &dir);
    let (service, _) = account_for_import(h.state());
    let element = h.state().project.as_ref().unwrap().active_element().element_id.clone();
    let bytes = image(4096, 2);
    service.project_imports.lock().unwrap().push(Ok(proposal(&element, bytes.clone())));
    h.state_mut().drop_file(write(&dir, "tuned.bin", &bytes));
    approve_project(&mut h);
    until(&mut h, "version wizard", |a| a.tools.import_wizard.is_some());
    assert_eq!(h.state().project.as_ref().unwrap().versions().versions.len(), 1);
    h.get_by_label("Import now").click();
    until(&mut h, "version stored", |a| a.tools.import_wizard.is_none());
    let p = h.state().project.as_ref().unwrap();
    let v = p.versions().versions.iter().find(|v| v.name == "tuned").unwrap();
    assert_eq!(p.version_bytes(&v.version_id, 0).unwrap().as_slice(), bytes);
    assert!(attachments(h.state()).iter().any(|a| a.version_id.as_ref() == Some(&v.version_id)));
}

#[test]
fn a_verified_container_result_never_reenters_the_import_service() {
    let dir = TempDir::new("extract-once");
    let mut h = app_offering(&dir, ServiceRegistry::new());
    let (service, _) = account_for_import(h.state());
    h.state_mut().new_from_extraction(dir.0.join("already-extracted.bin"), image(256, 7));
    crate::tests::settled(&mut h);
    assert!(h.state().tools.new_project.is_some());
    assert_eq!(service.count("import project"), 0);
}

#[test]
fn an_unavailable_destination_keeps_the_form_and_reviewed_image_for_retry() {
    use le_core::index::keys;
    let dir = TempDir::new("import-retry");
    let mut h = app_offering(&dir, ServiceRegistry::new());
    let bytes = image(4096, 42);
    let bin = write(&dir, "car.bin", &bytes);
    h.state_mut().drop_file(bin.clone());
    until(&mut h, "local project form", |a| a.tools.new_project.is_some());
    let blocked = write(&dir, "unavailable", b"occupied");
    let form = h.state_mut().tools.new_project.as_mut().unwrap();
    form.details.values.insert(keys::MAKE, "Reviewed make".into());
    form.destination = Some(blocked.join("car.ltproj"));
    press_create(&mut h);
    crate::tests::settled(&mut h);
    assert!(problem(h.state()).is_some_and(|e| e.contains("The project was not created")));
    assert!(h.state().project.is_none());
    assert_eq!(std::fs::read(&blocked).unwrap(), b"occupied");
    h.get_by_label("Choose folder…");

    // A write can still fail after the destination was reserved. The invalid
    // extension is rejected by the project library after directory creation.
    std::fs::write(&bin, b"changed after review").unwrap();
    let invalid = dir.0.join("car.wrong");
    h.state_mut().tools.new_project.as_mut().unwrap().destination = Some(invalid.clone());
    press_create(&mut h);
    crate::tests::settled(&mut h);
    assert!(!invalid.exists() && h.state().project.is_none());
    let form = h.state_mut().tools.new_project.as_mut().unwrap();
    assert!(form.rebuild.is_some() && form.conversion.is_some());
    assert_eq!(form.details.get(keys::MAKE), "Reviewed make");
    let replacement = dir.0.join("replacement");
    std::fs::create_dir(&replacement).unwrap();
    form.choose_folder(replacement.clone());
    click_create(&mut h);
    assert!(h.state().tools.new_project.is_none());
    let project = h.state().project.as_ref().unwrap();
    assert_eq!(project.root().parent(), Some(replacement.as_path()));
    assert_eq!(project.manifest().properties[keys::MAKE], "Reviewed make");
    assert_eq!(project.original(0).unwrap(), bytes);
    let attached = attachments(h.state());
    assert_eq!(attached.len(), 1);
    assert_eq!(std::fs::read(project.attachment_path(&attached[0]).unwrap()).unwrap(), bytes);
}

#[test]
fn creating_a_project_that_fails_removes_only_what_it_made() {
    let dir = TempDir::new("flow-cleanup");
    let mut h = app_offering(&dir, ServiceRegistry::new());
    let taken = dir.0.join("projects").join("taken.ltproj");
    std::fs::create_dir_all(&taken).unwrap();
    std::fs::write(taken.join("someone-elses.txt"), b"keep").unwrap();
    let request = |folder: &Path| crate::project::new::Request {
        element: Default::default(),
        layout: None,
        folder: folder.to_path_buf(),
        name: "x".into(),
        bytes: image(64, 1),
        properties: Default::default(),
        ident: None,
        outcome: None,
        original: None,
    };
    h.state_mut().create_project(request(&taken));
    assert!(problem(h.state()).as_deref().is_some_and(|t| t.contains("The project was not created")), "{:?}", problem(h.state()));
    assert!(taken.join("someone-elses.txt").is_file(), "a folder that was there before is never removed");
}

// ---- W4: identification by local identifiers --------------------------------------------

use le_services::Identified;
use le_services::testing::FakeIdentifier;

fn said(maker: &str, model: &str, confidence: f32) -> Identified {
    Identified {
        maker: Some(maker.into()),
        model: Some(model.into()),
        processor: None,
        byte_order: None,
        software: Some("SW1".into()),
        hardware: None,
        confidence,
        notes: vec![format!("{maker} read the part number")],
    }
}

fn identifiers(list: Vec<(&str, &str, Result<Option<Identified>, String>)>) -> ServiceRegistry {
    let mut r = ServiceRegistry::new();
    for (id, name, answer) in list {
        r.add_identifier(extension(id, name), Arc::new(FakeIdentifier::answering(answer))).unwrap();
    }
    r
}

/// A project on disk in the app's projects folder, opened.
pub(crate) fn open_project(h: &mut Harness<'static, EditorWindow>, dir: &TempDir) {
    let root = dir.0.join("projects").join("car.ltproj");
    drop(le_core::project::Project::create_with(&root, "car", image(4096, 5), Default::default()).unwrap());
    h.state_mut().load_project(crate::ProjectTarget::Open(root));
    crate::tests::settled(h);
    assert!(h.state().project.is_some());
}

fn identity(app: &EditorWindow) -> Option<serde_json::Value> {
    app.project.as_ref().unwrap().identity()
}

/// The whole of identity.json, with where the answer came from.
fn identity_file(app: &EditorWindow) -> serde_json::Value {
    let root = app.project.as_ref().unwrap().root();
    serde_json::from_slice(&std::fs::read(root.join("identity.json")).unwrap()).unwrap()
}

#[test]
fn reopening_a_matched_project_restores_the_title_note_without_another_identification() {
    use crate::services::extensions::{Guarded, tests::TestAccount};
    let dir = TempDir::new("flow-saved-ident");
    let mut h = app_offering(&dir, ServiceRegistry::new());
    let root = dir.0.join("projects").join("matched.ltproj");
    let mut project = le_core::project::Project::create(&root, "Matched", image(4096, 5)).unwrap();
    project.set_identity(serde_json::json!({"status":"matched", "identity":{"maker":"Example", "model":"ECU123"}})).unwrap();
    drop(project);

    let (fake, services) = le_services::testing::FakeServices::new().shared();
    let account = TestAccount { state: Arc::new(std::sync::Mutex::new(ProviderState::Ready)), services };
    let app = h.state();
    app.application.attach(Guarded::new(Box::new(account)), &app.ctx);
    assert!(h.state_mut().load_project(crate::ProjectTarget::Open(root)));
    crate::tests::settled(&mut h);
    let notes = h.state().chrome_state(true).notes;
    assert!(notes.iter().any(|(text, _)| text.contains("ECU123")), "{notes:?}");
    assert!(h.state().application.queue().entries().is_empty());
    assert_eq!(fake.count("identify"), 0);
    h.state_mut().close_project();
    assert!(h.state().identity.note.is_none());
}

#[test]
fn the_local_identifier_with_the_highest_confidence_is_kept_with_its_provider_marked() {
    let dir = TempDir::new("flow-ident");
    let r = identifiers(vec![
        ("low", "Low reader", Ok(Some(said("Lowco", "L1", 0.4)))),
        ("none", "Silent reader", Ok(None)),
        ("high", "High reader", Ok(Some(said("Highco", "H9", 0.9)))),
    ]);
    let mut h = app_offering(&dir, r);
    open_project(&mut h, &dir);
    // Nothing is asked of a build with no online service: the identifiers ran at once on open.
    until(&mut h, "the answer", |a| a.identity.local.is_none() && identity(a).is_some());
    let app = h.state();
    let saved = identity_file(app);
    assert_eq!(saved["source"], "local identification by extension High reader 1.5");
    assert_eq!(saved["result"]["identity"]["maker"], "Highco");
    assert_eq!(saved["result"]["local"]["provider"]["id"], "high");
    assert_eq!(saved["result"]["local"]["provider"]["version"], "1.5");
    assert_eq!(saved["result"]["local"]["confidence"].as_f64().map(|c| (c * 10.0).round()), Some(9.0));
    let props = &app.project.as_ref().unwrap().manifest().properties;
    assert_eq!((props.get("ecuMaker").map(String::as_str), props.get("ecuModel").map(String::as_str)), (Some("Highco"), Some("H9")));
    let note = app.identity.note.clone().unwrap();
    assert!(note.contains("identified by extension High reader 1.5") && note.contains("Highco read the part number"), "{note}");
    // And "pending" is not said anywhere.
    let notes = app.chrome_state(true).notes;
    assert!(notes.iter().all(|(t, _)| !t.contains("pending")), "{notes:?}");
}

#[test]
fn a_tie_goes_to_the_first_registered_and_asking_again_can_be_done_by_the_user() {
    let dir = TempDir::new("flow-tie");
    let r = identifiers(vec![
        ("first", "First reader", Ok(Some(said("Firstco", "F1", 0.7)))),
        ("second", "Second reader", Ok(Some(said("Secondco", "S1", 0.7)))),
    ]);
    let mut h = app_offering(&dir, r);
    open_project(&mut h, &dir);
    until(&mut h, "the answer", |a| a.identity.local.is_none() && identity(a).is_some());
    assert_eq!(identity_file(h.state())["result"]["local"]["provider"]["id"], "first");
    // The user asks again: it runs again and says so.
    h.state_mut().run(&egui::Context::default(), crate::chrome::Cmd::IdentifyLocally);
    assert!(h.state().identity.local.is_some(), "run off the UI thread");
    until(&mut h, "the second answer", |a| a.identity.local.is_none());
    assert!(h.state().identity.note.as_deref().is_some_and(|n| n.contains("identified by extension First reader 1.5")));
}

#[test]
fn a_failing_identifier_is_named_and_a_file_nobody_knows_says_so_when_asked() {
    let dir = TempDir::new("flow-ident-fail");
    let r = identifiers(vec![("bad", "Bad reader", Err("it ran out of time (5 s)".into())), ("unknown", "Unknown reader", Ok(None))]);
    let mut h = app_offering(&dir, r);
    open_project(&mut h, &dir);
    until(&mut h, "the automatic run", |a| a.identity.local.is_none() && a.identity.note.is_some());
    let note = h.state().identity.note.clone().unwrap();
    assert!(note.contains("it ran out of time (5 s)"), "{note}");
    assert!(identity(h.state()).is_none(), "nothing is saved when nobody recognised the file");
    h.state_mut().run(&egui::Context::default(), crate::chrome::Cmd::IdentifyLocally);
    until(&mut h, "the asked run", |a| a.identity.local.is_none());
    assert!(h.state().identity.note.as_deref().unwrap().contains("No identifier from a plugin or extension recognised this ECU file."));
}

#[test]
fn the_title_bar_never_says_pending_when_nothing_can_identify_and_names_what_a_blocked_identifier_needs() {
    let dir = TempDir::new("flow-title");
    // An open build: no account extension, no identifier.
    let mut h = app_offering(&dir, ServiceRegistry::new());
    open_project(&mut h, &dir);
    crate::tests::settled(&mut h);
    let notes = h.state().chrome_state(true).notes;
    assert!(notes.iter().all(|(t, _)| !t.contains("pending") && !t.contains("identif")), "{notes:?}");
    let p = h.state().project.as_ref().unwrap();
    let status = crate::services::ident::Status::of_with(p, &h.state().application.queue(), false, &h.state().identification_means());
    assert_eq!(status.label(), "ECU not identified");
    drop(h);

    // An identifier that needs a sign-in: the title bar says so.
    let dir = TempDir::new("flow-title-blocked");
    let mut r = identifiers(vec![("acct", "Account reader", Ok(Some(said("X", "Y", 1.0))))]);
    r.set_state("acct", ProviderState::NeedsSignIn { message: "Sign in under Plugins".into() });
    let mut h = app_offering(&dir, r);
    open_project(&mut h, &dir);
    crate::tests::settled(&mut h);
    let notes = h.state().chrome_state(true).notes;
    assert!(notes.iter().any(|(t, _)| t.contains("Account reader needs you to sign in: Sign in under Plugins")), "{notes:?}");
    assert!(notes.iter().all(|(t, _)| !t.contains("pending")), "{notes:?}");
    assert!(identity(h.state()).is_none(), "a provider that is not ready is never called");
    // The user asking says the same thing.
    h.state_mut().start_local_identification(true);
    assert!(h.state().identity.note.as_deref().unwrap().contains("needs you to sign in"));
}

// ---- W5: detectors, in one list -------------------------------------------------------------

use crate::services::extensions::tests::FakeDetector;

/// Exercise the same quick action in package-only and mixed-provider projects.
pub(crate) fn find_maps_for_review(h: &mut Harness<'static, EditorWindow>) {
    assert!(!h.state().plugins.is_running());
    h.get_by_label("Quick find maps").click();
    for _ in 0..500 {
        h.step();
        assert!(h.query_by_label("Upload and scan").is_none());
        if h.query_by_label("Sync map packs").is_some() {
            // Wait for the review to measure and centre before the next click.
            for _ in 0..4 {
                h.step();
            }
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("Find maps did not return a review: {:?}", h.state().grid.note);
}

#[test]
fn one_click_reviews_the_ready_extension_and_granted_wasm_plugin_and_skips_blocked_detectors() {
    use le_services::detect::{DetectOutput, ProposedMap, Storage};
    let dir = TempDir::new("flow-detect");
    le_ext::examples::install(&dir.0.join("plugins"), &["ff-runs"]).unwrap();
    let map = ProposedMap::new("Torque target", 0x100, 4, 2, Storage::U16LoHi);
    let (ready, ready_state) = FakeDetector::new(Ok(DetectOutput { maps: vec![map], log: vec![] }));
    let (later, later_state) = FakeDetector::new(Ok(Default::default()));
    let mut r = ServiceRegistry::new();
    r.add_detector(extension("ready-detector", "Fake detection"), ready).unwrap();
    r.add_detector(extension("later-detector", "Late detection"), later).unwrap();
    r.set_state("later-detector", ProviderState::NeedsConfiguration { message: "Enter the licence key".into() });
    let mut h = app_offering(&dir, r);
    {
        let app = h.state_mut();
        let provided = app.plugins.services().clone();
        app.plugins = crate::services::plugins::PluginsWindow::with_paths(
            dir.0.join("plugins"),
            None,
            Some(dir.0.join("grants.json")),
            le_ext::Limits::default(),
        );
        app.plugins.provide_for_test(provided);
        app.plugins.rescan();
        app.plugins.finish_checks();
    }
    let path = dir.0.join("projects/mixed.ltproj");
    let mut image = vec![0; 4096];
    image[0x300..0x360].fill(0xff);
    drop(le_core::project::Project::create(&path, "Mixed", image).unwrap());
    assert!(h.state_mut().load_project(crate::ProjectTarget::Open(path)));
    crate::tests::settled(&mut h);
    assert_eq!(h.state().plugins.detect_options().len(), 1, "ungranted commands and blocked detectors stay out");
    h.state_mut().plugins.grant_everything();
    h.step();
    assert_eq!(h.state().plugins.detect_options().len(), 2);
    assert_eq!(ready_state.lock().unwrap().calls, 0);
    assert_eq!(later_state.lock().unwrap().calls, 0);

    find_maps_for_review(&mut h);
    h.get_by_label("2 maps");
    assert_eq!(h.state().project.as_ref().unwrap().pack_list().count(), 0);
    assert_eq!(ready_state.lock().unwrap().calls, 1);
    assert_eq!(later_state.lock().unwrap().calls, 0);
    h.get_by_label("Sync map packs").click();
    until(&mut h, "both providers' packs", |app| !app.plugins.is_running());
    let project = h.state().project.as_ref().unwrap();
    assert_eq!(project.pack_list().count(), 2);
    let mut maps = project
        .pack_list()
        .map(|(p, _)| {
            assert_eq!(p.maps.len(), 1);
            let map = &p.maps[0];
            assert_eq!(map.element_id, project.active_element().element_id);
            assert!(map.potential);
            (map.address, map.name.as_str(), map.columns, map.rows, map.storage)
        })
        .collect::<Vec<_>>();
    maps.sort_by_key(|m| m.0);
    assert_eq!(
        maps,
        [(0x100, "Torque target", 4, 2, le_core::DataMode::U16LoHi), (0x300, "FF run at 00000300", 96, 1, le_core::DataMode::U8),]
    );
    assert_eq!(h.state().grid.changes.len(), 1);
    assert_eq!(ready_state.lock().unwrap().calls, 1);
    assert_eq!(later_state.lock().unwrap().calls, 0);
}

#[test]
fn no_ready_detector_disables_find_maps() {
    let dir = TempDir::new("flow-detect-none");
    let mut h = app_offering(&dir, ServiceRegistry::new());
    open_project(&mut h, &dir);
    crate::tests::settled(&mut h);
    assert!(!h.state().plugins.can_detect());
    assert!(h.get_by_label("Quick find maps").accesskit_node().is_disabled());
    assert_eq!(h.state().maps.detect_name, None);
}

// ---- W6: the Plugins window ------------------------------------------------------------

fn with_plugins(dir: &TempDir, names: &[&str], provided: ServiceRegistry, grant: bool) -> Harness<'static, EditorWindow> {
    le_ext::examples::install(&dir.0.join("plugins"), names).unwrap();
    let mut h = app_offering(dir, provided);
    {
        let app = h.state_mut();
        let provided = app.plugins.services().clone();
        app.plugins = crate::services::plugins::PluginsWindow::with_paths(
            dir.0.join("plugins"),
            None,
            Some(dir.0.join("grants.json")),
            le_ext::Limits::default(),
        );
        app.plugins.provide_for_test(provided);
        app.plugins.rescan();
        app.plugins.finish_checks();
        if grant {
            app.plugins.grant_everything();
        }
        app.plugins.open = true;
    }
    open_project(&mut h, dir);
    h.state_mut().plugins.open = true;
    crate::tests::settled(&mut h);
    h
}

#[test]
fn the_plugins_window_says_what_each_plugin_provides_where_it_is_used_and_what_was_left_out() {
    let dir = TempDir::new("flow-window");
    // Not granted: its service is left out, with the reason.
    let mut h = with_plugins(&dir, &["sum16-checksum"], ServiceRegistry::new(), false);
    h.get_by_label_contains("Services this plugin provides");
    // Said under the plugin, and again in the overview of providers once that is opened.
    assert_eq!(h.query_all_by_label_contains("Left out: Checksum method: 16-bit additive sum (big-endian) (contract 1)").count(), 1);
    assert!(h.query_all_by_label_contains("disabled").count() >= 1);
    h.get_by_label_contains("It would be used in: Checksums window.");
    // Granted: kind, contract, state and where the editor uses it.
    h.state_mut().plugins.grant_everything();
    crate::tests::settled(&mut h);
    h.get_by_label("Checksum method: 16-bit additive sum (big-endian) (contract 1), ready. Used in: Checksums window.");
    assert!(h.query_by_label_contains("Left out:").is_none());
}

#[test]
fn every_kind_has_its_own_phrase_for_where_the_editor_uses_it() {
    use le_services::ServiceKind::*;
    let phrases: Vec<&str> = [Checksum, Identify, FileConvert, MapConvert, Detect].iter().map(|k| k.used_by()).collect();
    assert_eq!(phrases, ["Checksums window", "Identification", "New project and import", "Map import", "Find maps"]);
}

#[test]
fn the_providers_overview_lists_every_provider_of_every_kind_with_its_state() {
    let dir = TempDir::new("flow-providers");
    let mut r = ServiceRegistry::new();
    r.add_checksum(extension("fake-sum", "Fake sum"), Arc::new(le_services::testing::FakeChecksum::new("fake-sum", 2))).unwrap();
    r.add_identifier(extension("fake-who", "Fake who"), Arc::new(FakeIdentifier::answering(Ok(None)))).unwrap();
    r.add_file_converter(extension("fake-file", "Fake file"), Arc::new(Scripted::new("Fake file", Ok(vec![])))).unwrap();
    r.add_map_converter(extension("fake-map", "Fake map"), Arc::new(le_services::testing::FakeMapConverter::new(&["fm"], true))).unwrap();
    r.add_detector(extension("fake-det", "Fake detection"), FakeDetector::new(Ok(Default::default())).0).unwrap();
    r.set_state("fake-who", ProviderState::NeedsSignIn { message: "Sign in under Plugins".into() });
    let mut h = with_plugins(&dir, &["sum16-checksum"], r, false);
    let omitted = "Left out: Checksum method: 16-bit additive sum (big-endian) (contract 1)";
    h.get_by_label_contains(omitted);
    h.get_by_label("Providers").click();
    crate::tests::settled(&mut h);
    // Every kind, with where it is used.
    for kind in [
        "Checksum method  (used in: Checksums window)",
        "ECU identifier  (used in: Identification)",
        "File converter  (used in: New project and import)",
        "Map definition converter  (used in: Map import)",
        "Map detector  (used in: Find maps)",
    ] {
        h.get_by_label(kind);
    }
    // Every provider with its state, whoever it comes from.
    h.get_by_label_contains("Fake sum \u{2014} from extension Fake sum 1.5, contract 1, ready");
    h.get_by_label_contains("Fake who \u{2014} from extension Fake who 1.5, contract 1, needs sign-in: Sign in under Plugins");
    // The overview repeats the reason from the plugin's own page.
    h.get_by_label_contains(omitted);
}

#[test]
fn the_providers_helper_names_plugins_and_extensions_for_each_service() {
    let dir = TempDir::new("flow-providers-text");
    let h = with_plugins(&dir, &["sum16-checksum"], ServiceRegistry::new(), true);
    let p = h.state().plugins.providers();
    let lines = p.plugin_lines("sum16-checksum", h.state().plugins.services_left_out());
    assert_eq!(lines, ["Checksum method: 16-bit additive sum (big-endian) (contract 1), ready. Used in: Checksums window."]);
    assert!(p.extension_lines().is_empty());
}

#[test]
fn a_late_local_identification_needs_a_current_provider_and_unchanged_identity() {
    for revoked in [false, true] {
        let dir = TempDir::new("late-local");
        let registry = identifiers(vec![("local", "Local reader", Ok(Some(said("Slow", "Old", 1.0))))]);
        let mut h = app_offering(&dir, registry);
        let root = dir.0.join("projects").join("car.ltproj");
        drop(le_core::project::Project::create(&root, "car", image(4096, 5)).unwrap());
        assert!(h.state_mut().load_project(crate::ProjectTarget::Open(root)));
        assert!(h.state().identity.local.is_some());
        let expected = if revoked {
            h.state_mut().plugins.provide_for_test(ServiceRegistry::new());
            None
        } else {
            let newer = serde_json::json!({"identity": {"maker": "New"}});
            h.state_mut().project.as_mut().unwrap().set_identity(newer.clone()).unwrap();
            Some(newer)
        };
        until(&mut h, "the late local result", |a| a.identity.local.is_none());
        assert_eq!(identity(h.state()), expected);
    }
}

#[test]
fn review_hex_in_bin_and_srecord_keep_sparse_layouts() {
    use le_core::formats::FileFormat;
    let hex = b":021000000102EB\n:021006000304E1\n:0400000500001006E1\n:00000001FF\n";
    let srec = b"S307000010000102E5\nS307000010060304DB\nS5030002FA\nS70500001006E4\n";
    for (name, source, format) in [
        ("sparse.bin", hex.as_slice(), FileFormat::IntelHex),
        ("sparse.txt", hex.as_slice(), FileFormat::IntelHex),
        ("sparse.mod", srec.as_slice(), FileFormat::SRecord),
    ] {
        let dir = TempDir::new("import-records");
        let mut h = app_offering(&dir, ServiceRegistry::new());
        let path = write(&dir, name, source);
        assert_eq!(crate::project::drop_in::classify(&path), crate::project::drop_in::Kind::Image(format));
        h.state_mut().drop_file(path);
        click_create(&mut h);
        let p = h.state().project.as_ref().unwrap();
        assert_eq!(p.original(0).unwrap(), [1, 2, 0xFF, 0xFF, 0xFF, 0xFF, 3, 4], "{name}");
        let layout = p.working_layout(0).unwrap();
        assert_eq!(layout.format(), format);
        assert_eq!(layout.base_address, 0x1000);
        assert_eq!(layout.blocks.len(), 2);
        assert_eq!(layout.entry_point(), Some(0x1006));
        let kept = attachments(h.state()).remove(0);
        assert_eq!(std::fs::read(p.attachment_path(&kept).unwrap()).unwrap(), source);
    }
}
