use std::fs;

use super::*;
use crate::project::formats_io::{CHECKSUM_ACCEPT, ExportAsk};
use crate::services::extensions::tests::TempDir;
use crate::{Project, ProjectTarget};
use egui_kittest::{Harness, kittest::Queryable};
use le_core::formats::FileFormat;

fn input(dir: &TempDir) -> Import {
    let mut import = Import::new(dir.0.clone());
    let low = dir.0.join("read-low.bin");
    let high = dir.0.join("read-high.bin");
    fs::write(&low, [0x13; 2048]).unwrap();
    fs::write(&high, [0x28; 2048]).unwrap();
    import.low = Some(Chip::read(low).unwrap());
    import.high = Some(Chip::read(high).unwrap());
    import
}

#[test]
fn chip_dialog_creates_a_normal_project_and_exports_edits_after_reopening() {
    let dir = TempDir::new("chips");
    let mut app = crate::tests::app(&egui::Context::default());
    let (service, _) = crate::flow_tests::account_for_import(&app);
    service.project_imports.lock().unwrap().push(Ok(crate::flow_tests::proposal("image", [0x28, 0x13].repeat(2048))));
    app.tools.chips = Some(input(&dir));
    let mut h = Harness::builder()
        .with_size([1300.0, 880.0])
        .with_max_steps(40)
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, app: &mut EditorWindow| app.frame(ui, None), app);
    h.run();
    assert!(h.get_by_label("read-low.bin").rect().width() >= 60.0);
    assert!(h.get_by_label("read-high.bin").rect().width() >= 60.0);
    h.get_by_label_contains("Combined image");
    h.get_by_label(Order::HighEven.label()).click();
    h.run();
    assert_eq!(service.count("import project"), 0);
    #[cfg(feature = "render-tests")]
    if let Some(folder) = std::env::var_os("LT_RENDER_DIR") {
        h.render().unwrap().save(PathBuf::from(folder).join("chip-import.png")).unwrap();
    }
    // A same-size replacement after selection must not change the conversion or the retained source.
    fs::write(dir.0.join("read-high.bin"), [0x51; 2048]).unwrap();
    h.get_by_label("Combine files").click();
    crate::flow_tests::approve_project(&mut h);
    crate::flow_tests::until(&mut h, "chip result", |a| a.tools.new_project.is_some());
    h.run();
    if h.query_by_label("Don't wait: fill in by hand").is_some() {
        h.get_by_label("Don't wait: fill in by hand").click();
        h.run();
    }
    h.get_by_label_contains("LOW read-low.bin");
    fs::write(dir.0.join("read-high.bin"), b"changed after approval").unwrap();
    h.get_by_label("Create").click();
    h.run();
    let root = h.state().project.as_ref().unwrap().root().to_path_buf();
    drop(h);
    let mut app = crate::tests::app(&egui::Context::default());
    assert!(app.load_project(ProjectTarget::Open(root)));
    assert_eq!(app.grid.image.data(), [0x28, 0x13].repeat(2048));
    let p = app.project.as_ref().unwrap();
    let sources = p.attachments().unwrap();
    assert_eq!(sources.len(), 2);
    assert!(sources.iter().any(|a| fs::read(p.attachment_path(a).unwrap()).unwrap() == [0x28; 2048]));
    app.grid.jump(2);
    app.grid.type_nibble(10);
    let base = dir.0.join("changed.bin");
    let ask = ExportAsk::for_document(base.clone(), FileFormat::Binary, &app.grid, app.project.as_ref().unwrap());
    assert!(ask.split.as_ref().unwrap().enabled);
    app.tools.export_ask = Some(ask);
    let mut h = Harness::builder()
        .with_size([1300.0, 880.0])
        .with_max_steps(40)
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, app: &mut EditorWindow| app.frame(ui, None), app);
    h.run();
    h.get_by_label_contains("changed.LOW.bin");
    h.get_by_label_contains("changed.HIGH.bin");
    h.get_by_label("Pre-export checks");
    h.get_by_label(CHECKSUM_ACCEPT).click();
    h.run();
    #[cfg(feature = "render-tests")]
    if let Some(folder) = std::env::var_os("LT_RENDER_DIR") {
        h.render().unwrap().save(PathBuf::from(folder).join("chip-export.png")).unwrap();
    }
    h.get_by_label("Export").click();
    h.run();
    assert!(!base.exists());
    let low = fs::read(base.with_extension("LOW.bin")).unwrap();
    let high = fs::read(base.with_extension("HIGH.bin")).unwrap();
    assert_eq!(low, [0x13; 2048]);
    assert_eq!(&high[..3], [0x28, 0xA8, 0x28]);
    assert_eq!(fs::read(dir.0.join("read-high.bin")).unwrap(), b"changed after approval");
    assert_eq!(fs::read(dir.0.join("read-low.bin")).unwrap(), [0x13; 2048]);
    let project = h.state().project.as_ref().unwrap();
    assert_eq!(project.original(0).unwrap(), [0x28, 0x13].repeat(2048));
    let receipts = project.receipts().unwrap();
    assert_eq!(receipts.len(), 2);
    assert!(receipts.iter().all(|r| r.unsaved_edits && r.confirmed));
    assert_eq!(receipts[0].file_sha256, fsio::sha256_hex(&low));
    assert_eq!(receipts[1].file_sha256, fsio::sha256_hex(&high));
    assert_eq!(receipts[0].image_sha256, fsio::sha256_hex(h.state().grid.image.data()));
}

#[test]
fn chip_import_rejects_the_same_file_and_never_guesses_text_formats() {
    let dir = TempDir::new("chips-raw");
    let mut import = input(&dir);
    import.high = Some(Chip::read(dir.0.join("read-low.bin")).unwrap());
    assert!(import.layout().is_err());
    let path = dir.0.join("raw.hex");
    fs::write(&path, b":00000001FF").unwrap();
    assert_eq!(Chip::read(path.clone()).unwrap().data, b":00000001FF");
    fs::write(&path, []).unwrap();
    assert!(Chip::read(path).is_err());
}

#[test]
fn chip_export_refuses_invalid_metadata_resize_or_a_late_collision_and_allows_one_file() {
    let dir = TempDir::new("chip-collision");
    let root = dir.0.join("pair.ltproj");
    let layout = input(&dir).layout().unwrap();
    let mut project = Project::create(&root, "Pair", vec![44; 4096]).unwrap();
    let base = dir.0.join("edited.bin");
    project.set_property(LAYOUT, "invalid").unwrap();
    assert!(Split::new(&project, &base, 4096).unwrap().validate(&project, 4096).is_err());
    project.set_property(LAYOUT, &serde_json::to_string(&layout).unwrap()).unwrap();
    assert!(Split::new(&project, &base, 4097).unwrap().validate(&project, 4097).is_err());
    drop(project);
    let mut app = crate::tests::app(&egui::Context::default());
    assert!(app.load_project(ProjectTarget::Open(root)));
    let ask = ExportAsk::for_document(base.clone(), FileFormat::Binary, &app.grid, app.project.as_ref().unwrap());
    let high = base.with_extension("HIGH.bin");
    fs::write(&high, b"keep").unwrap();
    app.export_checked(ask, 0);
    assert_eq!(fs::read(high).unwrap(), b"keep");
    assert!(!base.with_extension("LOW.bin").exists());
    assert!(app.project.as_ref().unwrap().receipts().unwrap().is_empty());
    let mut ask = ExportAsk::for_document(base.clone(), FileFormat::Binary, &app.grid, app.project.as_ref().unwrap());
    ask.split.as_mut().unwrap().enabled = false;
    app.export_checked(ask, 0);
    assert_eq!(fs::read(&base).unwrap(), vec![44; 4096]);
    assert_eq!(app.project.as_ref().unwrap().receipts().unwrap().len(), 1);
    let ask = ExportAsk::for_document(base, FileFormat::IntelHex, &app.grid, app.project.as_ref().unwrap());
    assert!(ask.split.is_none());
}
