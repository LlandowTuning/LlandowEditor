//! Exercise a granted WebAssembly map converter through the editor's drop and review UI.
use super::*;
use crate::services::plugins::PluginsWindow;
use le_core::maps::{MapDef, Origin, Pack};
use le_core::project::Project;
use le_ext::{Grants, Limits};

const MANIFEST: &str = r#"
id = "mapx"
name = "MapX plugin"
version = "1.2.3"
interface = 1
revision = 3
wasm = "reader.wasm"
capabilities = ["input.read"]

[[services]]
id = "reader"
kind = "map-convert"
title = "MapX reader"
extensions = ["mapx"]
"#;

// A test format with a 4 KiB header. The recognition call sees just that
// header. The conversion call reads the LTDef payload from the selected file.
const MODULE: &str = r#"(module
    (import "lt_ext_v1" "input_len" (func $len (result i64)))
    (import "lt_ext_v1" "input_read" (func $read (param i64 i32 i32) (result i32)))
    (import "lt_ext_v1" "result" (func $result (param i32 i32) (result i32)))
    (memory (export "memory") 1)
    (data (i32.const 16) "true")
    (data (i32.const 24) "false")
    (func (export "lt_ext_version") (result i32) i32.const 1)
    (func (export "lt_alloc") (param i32) (result i32) i32.const 1024)
    (func (export "lt_run") (param i32 i32) (result i32)
        i64.const 0 i32.const 0 i32.const 4 call $read drop
        i32.const 0 i32.load i32.const 0x5850414d i32.ne
        if i32.const 24 i32.const 5 call $result return end
        call $len i64.const 4096 i64.le_u
        if i32.const 16 i32.const 4 call $result return end
        i32.const 8192
        i64.const 4096 i32.const 8192 i32.const 57344 call $read
        call $result))"#;

fn preview(dir: &TempDir) -> Harness<'static, EditorWindow> {
    let plugins = dir.0.join("plugins");
    let folder = plugins.join("mapx");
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
    assert_eq!(app.plugins.services().map_converters().len(), 1);
    assert!(!app.application.has_account());
    open_project(&mut h, dir);
    let project = h.state().project.as_ref().unwrap();
    let mut pack = Pack::new("MapX example", Origin::User);
    pack.maps.push(MapDef::new("Throttle", &project.active_element().element_id, 64, 4, 1, le_core::DataMode::U8));
    let mut input = vec![b' '; 4096];
    input[..4].copy_from_slice(b"MAPX");
    input.extend(le_core::ltdef::export(project.manifest(), None, &pack, None).unwrap().bytes());
    h.state_mut().drop_file(write(dir, "sample.mapx", &input));
    for label in ["Convert", "1 map read."] {
        for _ in 0..400 {
            h.step();
            if h.query_by_label(label).is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        crate::tests::settled(&mut h);
        assert!(h.query_by_label(label).is_some(), "missing {label} — {:?}", h.state().maps.problem);
        assert!(h.query_by_label("Upload and convert").is_none());
        assert_eq!(h.state().project.as_ref().unwrap().pack_list().count(), 0);
        assert!(attachments(h.state()).is_empty());
        if label == "Convert" {
            h.get_by_label(label).click();
        }
    }
    if let Some(review) = h.query_by_label("I reviewed the placement and conversion report") {
        review.click();
        crate::tests::settled(&mut h);
    }
    h
}

#[test]
fn a_granted_wasm_map_converter_imports_without_an_account_and_preserves_provenance() {
    let dir = TempDir::new("mapx");
    let mut h = preview(&dir);
    let path = dir.0.join("sample.mapx");
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, b"changed during review").unwrap();
    h.get_by_label("Import").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Imported maps");
    assert_eq!(h.state().grid.changes.len(), 1);
    let project = Project::open_read_only(h.state().project.as_ref().unwrap().root()).unwrap();
    assert_eq!(project.pack_list().count(), 1);
    let pack = project.pack_list().next().unwrap().0;
    assert!(pack.is_source() && pack.origin == Origin::Imported);
    assert_eq!(pack.maps.len(), 1);
    assert_eq!(pack.maps[0].name, "Throttle");
    assert_eq!(pack.maps[0].element_id, project.active_element().element_id);
    let source = pack.source.as_ref().unwrap();
    assert_eq!(source.file_name, "sample.mapx");
    let provider = source.converter.as_ref().unwrap();
    assert_eq!(provider.id, "mapx/reader");
    assert_eq!(provider.name, "MapX reader");
    assert_eq!(provider.source, le_core::provenance::PLUGIN);
    assert_eq!(provider.version, "1.2.3");
    assert_eq!(provider.contract, 1);
    assert_eq!(provider.plugin_hash, Some(le_ext::trust::plugin_hash(MANIFEST.as_bytes(), &wat::parse_str(MODULE).unwrap())));
    let kept = project.attachments().unwrap().into_iter().find(|a| a.is_map_list()).unwrap();
    assert_eq!(kept.pack_id.as_ref(), Some(&pack.pack_id));
    assert_eq!(std::fs::read(project.attachment_path(&kept).unwrap()).unwrap(), bytes);
    assert_eq!(project.original(0).unwrap(), project.working(0).unwrap());
}

#[test]
fn revoking_the_map_converter_during_review_leaves_the_project_untouched() {
    let dir = TempDir::new("mapx-revoked");
    let mut h = preview(&dir);
    let path = dir.0.join("grants.json");
    let mut grants = Grants::load(&path);
    grants.revoke("mapx");
    grants.save(&path).unwrap();
    h.state_mut().plugins.rescan();
    h.state_mut().plugins.finish_checks();
    assert!(h.state().plugins.services().map_converters().is_empty());
    crate::tests::settled(&mut h);
    assert!(h.query_by_label("Import").is_none_or(|button| button.accesskit_node().is_disabled()));
    assert_eq!(h.state().project.as_ref().unwrap().pack_list().count(), 0);
    assert!(attachments(h.state()).is_empty());
    assert_eq!(h.state().grid.changes.len(), 0);
}

#[test]
fn native_drops_and_version_picker_use_the_local_reader_without_an_account() {
    let dir = TempDir::new("direct-ltdef");
    let mut h = app_offering(&dir, ServiceRegistry::new());
    open_project(&mut h, &dir);
    assert!(!h.state().online());
    let p = h.state().project.as_ref().unwrap();
    let mut pack = Pack::new("Fuel", Origin::User);
    pack.maps.push(MapDef::new("Local trim", &p.active_element().element_id, 72, 4, 2, le_core::DataMode::U8));
    let text = le_core::ltdef::export(p.manifest(), None, &pack, None).unwrap();
    let path = write(&dir, "test.LTDEF", text.as_bytes());
    h.state_mut().drop_file(path.clone());
    crate::tests::settled(&mut h);
    h.get_by_label("1 map read.");
    assert!(h.query_by_label("Upload and convert").is_none());
    assert!(attachments(h.state()).is_empty());
    h.get_by_label("Cancel").click();
    crate::tests::settled(&mut h);
    assert_eq!(h.state().project.as_ref().unwrap().pack_list().count(), 0);
    h.state_mut().start_import(path.clone());
    crate::tests::settled(&mut h);
    assert!(h.state().tools.incoming.is_none());
    h.get_by_label("Imported maps  ›  test.LTDEF");
    h.get_by_label("Import").click();
    crate::tests::settled(&mut h);
    let p = h.state().project.as_ref().unwrap();
    let (original, _) = p.pack_list().next().unwrap();
    let id = original.pack_id.clone();
    assert!(original.is_source());
    let meta = original.source.as_ref().unwrap();
    assert!(meta.converter.is_none());
    assert_eq!(meta.format, "LTDef");
    assert_eq!(p.versions().versions.len(), 1);
    let mut next = pack;
    next.maps[0].name = "Revised trim".into();
    let revision = le_core::ltdef::export(p.manifest(), None, &next, None).unwrap();
    std::fs::write(&path, &revision).unwrap();
    h.state_mut().drop_file(path);
    crate::tests::settled(&mut h);
    h.get_by_label("Update pack").click();
    crate::tests::settled(&mut h);
    let p = Project::open_read_only(h.state().project.as_ref().unwrap().root()).unwrap();
    assert_eq!(p.pack_list().count(), 1);
    assert_eq!(p.pack(&id).unwrap().maps[0].name, "Revised trim");
    assert_eq!(p.original(0).unwrap(), p.working(0).unwrap());
}

#[test]
fn an_existing_account_never_receives_a_native_or_invalid_ltdef() {
    let dir = TempDir::new("ltdef-is-local");
    let mut registry = ServiceRegistry::new();
    registry
        .add_map_converter(extension("all", "Any input"), Arc::new(le_services::testing::FakeMapConverter::new(&["ltdef"], true)))
        .unwrap();
    let mut h = app_offering(&dir, registry);
    let (calls, _) = account_for_import(h.state());
    open_project(&mut h, &dir);
    let p = h.state().project.as_ref().unwrap();
    let mut pack = Pack::new("Local", Origin::User);
    pack.maps.push(MapDef::new("Local", &p.active_element().element_id, 8, 1, 1, le_core::DataMode::U8));
    let bytes = le_core::ltdef::export(p.manifest(), None, &pack, None).unwrap();
    let mut wrong: serde_json::Value = serde_json::from_str(&bytes).unwrap();
    wrong["target"]["sha256"] = serde_json::json!("ab".repeat(32));
    for data in [b"bad".to_vec(), serde_json::to_vec(&wrong).unwrap()] {
        h.state_mut().drop_file(write(&dir, "bad.ltdef", &data));
        assert!(h.state().maps.problem.is_some());
        h.state_mut().maps.problem = None;
        crate::tests::settled(&mut h);
        assert!(h.query_by_label("Upload and convert").is_none());
        assert!(h.query_by_label("Convert").is_none());
    }
    let renamed = format!("\u{feff}{bytes}");
    h.state_mut().drop_file(write(&dir, "renamed.json", renamed.as_bytes()));
    crate::tests::settled(&mut h);
    h.get_by_label("1 map read.");
    h.get_by_label("Import").click();
    crate::tests::settled(&mut h);
    let p = h.state().project.as_ref().unwrap();
    let meta = p.pack_list().next().unwrap().0.source.as_ref().unwrap();
    assert!(meta.converter.is_none());
    assert_eq!(meta.file_name, "renamed.json");
    assert_eq!(calls.count("ltdef"), 0);
    assert_eq!(calls.count("convert"), 0);
}
