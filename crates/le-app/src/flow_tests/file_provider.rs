//! Exercise a granted file converter in the editor without an account extension.
use super::*;
use crate::services::plugins::PluginsWindow;
use le_core::project::Project;
use le_ext::{Grants, Limits};

const MANIFEST: &str = r#"
id = "ecuimg"
name = "ECU image plugin"
version = "1.2.3"
interface = 1
revision = 3
wasm = "reader.wasm"
capabilities = ["input.read"]

[[services]]
id = "reader"
kind = "file-convert"
title = "ECU image reader"
extensions = ["ecuimg"]
"#;

// The 4 KiB probe contains the header only. A conversion strips that
// header and returns the next 4 KiB as a single flash image.
const MODULE: &str = r#"(module
    (import "lt_ext_v1" "input_len" (func $len (result i64)))
    (import "lt_ext_v1" "input_read" (func $read (param i64 i32 i32) (result i32)))
    (import "lt_ext_v1" "output_write" (func $write (param i32 i32) (result i64)))
    (import "lt_ext_v1" "result" (func $result (param i32 i32) (result i32)))
    (memory (export "memory") 1)
    (data (i32.const 16) "true")
    (data (i32.const 24) "false")
    (data (i32.const 32) "{\"elements\":[{\"name\":\"Flash\",\"offset\":0,\"len\":4096}]}")
    (func (export "lt_ext_version") (result i32) i32.const 1)
    (func (export "lt_alloc") (param i32) (result i32) i32.const 1024)
    (func (export "lt_run") (param i32 i32) (result i32)
        i64.const 0 i32.const 0 i32.const 4 call $read drop
        i32.const 0 i32.load i32.const 0x49554345 i32.ne
        if i32.const 24 i32.const 5 call $result return end
        call $len i64.const 4096 i64.le_u
        if i32.const 16 i32.const 4 call $result return end
        i32.const 8192
        i64.const 4096 i32.const 8192 i32.const 4096 call $read
        call $write drop
        i32.const 32 i32.const 53 call $result))"#;

fn container(seed: u8) -> Vec<u8> {
    let mut file = vec![0; 4096];
    file[..4].copy_from_slice(b"ECUI");
    file.extend(image(4096, seed));
    file
}

fn offline_editor(dir: &TempDir) -> Harness<'static, EditorWindow> {
    let plugins = dir.0.join("plugins");
    let folder = plugins.join("ecuimg");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("plugin.toml"), MANIFEST).unwrap();
    std::fs::write(folder.join("reader.wasm"), wat::parse_str(MODULE).unwrap()).unwrap();
    let found = le_ext::trust::read_folder(&folder);
    let manifest = found.manifest.unwrap();
    let mut grants = Grants::default();
    grants.grant(&manifest, &found.hash, &manifest.requested());
    let path = dir.0.join("grants.json");
    grants.save(&path).unwrap();

    let mut h = app_offering(dir, ServiceRegistry::new());
    let app = h.state_mut();
    app.plugins = PluginsWindow::with_paths(plugins, None, Some(path), Limits::default());
    app.plugins.rescan();
    app.plugins.finish_checks();
    assert_eq!(app.plugins.services().file_converters().len(), 1);
    assert!(!app.application.has_account());
    h
}

fn convert(h: &mut Harness<'static, EditorWindow>) {
    for _ in 0..400 {
        h.step();
        if h.query_by_label("Convert").is_some() || h.state().tools.incoming.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    crate::tests::settled(h);
    assert!(h.query_by_label("Scan").is_none());
    assert!(h.query_by_label("Convert").is_some(), "missing converter — {:?}", problem(h.state()));
    h.get_by_label("Convert").click();
}

fn review(h: &mut Harness<'static, EditorWindow>) {
    convert(h);
    until(h, "converted image", |a| a.tools.incoming.as_ref().is_some_and(|i| i.ready()));
    crate::tests::settled(h);
    h.get_by_label("Continue").click();
    crate::tests::settled(h);
}

fn check_source(p: &Project, version: &str, name: &str, bytes: &[u8]) {
    let file = p.attachments().unwrap().into_iter().find(|a| a.version_id.as_deref() == Some(version)).unwrap();
    assert_eq!(file.file_name, name);
    assert_eq!(std::fs::read(p.attachment_path(&file).unwrap()).unwrap(), bytes);
    let provider = &file.conversion.unwrap().provider;
    assert_eq!(provider.id, "ecuimg/reader");
    assert_eq!(provider.name, "ECU image reader");
    assert_eq!(provider.source, le_core::provenance::PLUGIN);
    assert_eq!(provider.version, "1.2.3");
    assert_eq!(provider.contract, 1);
    assert_eq!(provider.plugin_hash, Some(le_ext::trust::plugin_hash(MANIFEST.as_bytes(), &wat::parse_str(MODULE).unwrap())));
}

#[test]
fn wasm_imports_a_project_and_version_offline_and_keeps_both_reviewed_inputs() {
    let dir = TempDir::new("ecuimg-offline");
    let mut h = offline_editor(&dir);
    let stock = write(&dir, "stock.ecuimg", &container(1));
    h.state_mut().drop_file(stock.clone());
    review(&mut h);
    assert!(projects_in(&dir).is_empty());
    std::fs::write(&stock, b"changed before project creation").unwrap();
    click_create(&mut h);
    assert_eq!(h.state().project.as_ref().unwrap().original(0).unwrap(), image(4096, 1));

    let tuned = write(&dir, "tuned.ecuimg", &container(2));
    h.state_mut().start_import(tuned.clone());
    review(&mut h);
    until(&mut h, "version wizard", |a| a.tools.import_wizard.is_some());
    assert_eq!(h.state().project.as_ref().unwrap().versions().versions.len(), 1);
    std::fs::write(&tuned, b"changed before version import").unwrap();
    h.get_by_label("Import now").click();
    until(&mut h, "stored version", |a| a.tools.import_wizard.is_none());
    let root = h.state().project.as_ref().unwrap().root().to_owned();
    drop(h);

    let p = Project::open(&root).unwrap();
    assert_eq!(p.versions().versions.len(), 2);
    assert_eq!(p.original(0).unwrap(), image(4096, 1));
    assert_eq!(p.working(0).unwrap(), p.original(0).unwrap());
    let version = p.versions().versions.iter().find(|v| v.version_id != p.versions().original_version_id).unwrap();
    assert_eq!(p.version_bytes(&version.version_id, 0).unwrap().as_slice(), image(4096, 2));
    check_source(&p, &p.versions().original_version_id, "stock.ecuimg", &container(1));
    check_source(&p, &version.version_id, "tuned.ecuimg", &container(2));
}

#[test]
fn revoking_the_file_converter_in_the_version_wizard_discards_the_import() {
    let dir = TempDir::new("ecuimg-revoked");
    let mut h = offline_editor(&dir);
    open_project(&mut h, &dir);
    h.state_mut().drop_file(write(&dir, "version.ecuimg", &container(3)));
    review(&mut h);
    until(&mut h, "version wizard", |a| a.tools.import_wizard.is_some());
    let path = dir.0.join("grants.json");
    let mut grants = Grants::load(&path);
    grants.revoke("ecuimg");
    grants.save(&path).unwrap();
    h.state_mut().plugins.rescan();
    h.state_mut().plugins.finish_checks();
    assert!(h.state().plugins.services().file_converters().is_empty());
    crate::tests::settled(&mut h);
    assert!(h.query_by_label("Import now").is_none_or(|button| button.accesskit_node().is_disabled()));
    let p = h.state().project.as_ref().unwrap();
    assert_eq!(p.versions().versions.len(), 1);
    assert_eq!(p.working(0).unwrap(), image(4096, 5));
    assert!(attachments(h.state()).is_empty());
}

#[test]
fn a_truncated_converter_payload_cannot_create_a_project() {
    let dir = TempDir::new("ecuimg-short");
    let mut h = offline_editor(&dir);
    h.state_mut().new_project_from(write(&dir, "short.ecuimg", &container(1)[..4104]));
    convert(&mut h);
    until(&mut h, "rejected file", |a| a.tools.incoming.is_none());
    assert!(problem(h.state()).is_some_and(|text| text.contains("wrote only 8 bytes")));
    assert!(h.state().tools.new_project.is_none());
    assert!(projects_in(&dir).is_empty());
}

#[test]
fn converted_versions_and_local_ltdef_work_with_a_signed_out_account() {
    use crate::services::converting::Purpose;
    use le_core::maps::{MapDef, Origin, Pack};
    let dir = TempDir::new("plugin-group");
    let mut h = offline_editor(&dir);
    let (service, state) = account_for_import(h.state());
    *state.lock().unwrap() = ProviderState::NeedsSignIn { message: "signed out".into() };
    crate::tests::settled(&mut h);
    let original = Project::create(&dir.0.join("fixture.ltproj"), "Original", image(4096, 1)).unwrap();
    let mut pack = Pack::new("Calibration", Origin::User);
    pack.maps.push(MapDef::new("Torque", &original.active_element().element_id, 16, 2, 1, le_core::DataMode::U8));
    let definition = le_core::ltdef::export(original.manifest(), None, &pack, None).unwrap();
    let files = vec![
        write(&dir, "stage.ecuimg", &container(2)),
        write(&dir, "definitions.ltdef", definition.as_bytes()),
        write(&dir, "stock.ecuimg", &container(1)),
    ];
    let root = dir.0.join("projects");
    h.state_mut().begin_incoming(files, Purpose::New { root, destination: None, chips: None });
    wait_for_converter(&mut h, "Convert");
    assert!(h.query_by_label("Scan").is_none());
    h.get_by_label_contains("stock.ecuimg").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Convert").click();
    until(&mut h, "group review", |a| a.tools.incoming.as_ref().is_some_and(|i| i.ready()));
    crate::tests::settled(&mut h);
    for label in [
        "Add stage.ecuimg · Flash as a child",
        "Include the local LTDef in this new project",
        "I reviewed the selections, omissions and warnings",
        "Continue",
    ] {
        h.get_by_label(label).click();
        crate::tests::settled(&mut h);
    }
    click_create(&mut h);
    let p = h.state().project.as_ref().unwrap();
    assert_eq!(p.original(0).unwrap(), image(4096, 1));
    assert_eq!(p.verify_versions().unwrap(), 2);
    let child = &p.versions().versions[1].version_id;
    assert_eq!(p.version_bytes(child, 0).unwrap().as_slice(), image(4096, 2));
    check_source(p, child, "stage.ecuimg", &container(2));
    check_source(p, &p.versions().original_version_id, "stock.ecuimg", &container(1));
    let maps = p.pack_list().next().unwrap().0;
    assert!(maps.is_source());
    assert_eq!(maps.maps[0].name, "Torque");
    assert_eq!(service.count("import project"), 0);
    assert_eq!(service.count("identify"), 0);
}

#[test]
fn a_converter_can_supply_both_chips_without_changing_the_order() {
    use crate::services::converting::Purpose;
    use le_core::formats::chips::{ChipLayout, Order};
    let dir = TempDir::new("offline-chips");
    let mut h = offline_editor(&dir);
    let low = write(&dir, "low.ecuimg", &container(2));
    let high = write(&dir, "high.ecuimg", &container(3));
    let layout = ChipLayout { order: Order::HighEven, low_len: container(2).len(), high_len: container(3).len() };
    let chips = Some(crate::project::chips::Source { high, layout, data: [container(2), container(3)] });
    h.state_mut().begin_incoming(vec![low], Purpose::New { root: dir.0.join("projects"), destination: None, chips });
    review(&mut h);
    click_create(&mut h);
    let p = h.state().project.as_ref().unwrap();
    let actual: ChipLayout = serde_json::from_str(&p.manifest().properties["twoChipLayout"]).unwrap();
    assert_eq!(actual.order, Order::HighEven);
    assert_eq!(actual.split(p.original(0).unwrap()).unwrap(), (image(4096, 2), image(4096, 3)));
    assert_eq!(p.attachments().unwrap().len(), 2);
}
