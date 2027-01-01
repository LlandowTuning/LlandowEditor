use super::*;
use eframe::egui;
use egui_kittest::kittest::Queryable;

fn temp_dir(what: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("lt-formats-io-{what}-{}-{}", std::process::id(), le_core::maps::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_hex_export_reads_back_as_the_same_bytes() {
    let dir = temp_dir("hex");
    let bytes: Vec<u8> = (0..1000u32).map(|i| (i * 7) as u8).collect();
    for (format, ext) in [(FileFormat::IntelHex, "hex"), (FileFormat::SRecord, "s19"), (FileFormat::Binary, "bin")] {
        let path = dir.join(format!("x.{ext}"));
        ExportOptions { format, base: 0x8000, include_gaps: false }.write(&path, &bytes, None).unwrap();
        assert_eq!(read_image(&path, bytes.len()).unwrap().bytes, bytes, "{ext}");
    }
    assert!(read_image(&dir.join("x.hex"), 999).unwrap_err().contains("Intel HEX"));
    let _ = std::fs::remove_dir_all(&dir);
}

fn ask_harness(format: FileFormat) -> egui_kittest::Harness<'static, (ExportAsk, Option<ExportAction>)> {
    let ask = ExportAsk::new("out.hex".into(), format);
    egui_kittest::Harness::builder().with_size(egui::vec2(700.0, 500.0)).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (ask, answer): &mut (ExportAsk, Option<ExportAction>)| {
            if let Some(a) = ask.show(ui.ctx(), 4096) {
                *answer = Some(a);
            }
        },
        (ask, None),
    )
}

#[test]
fn export_rejects_overflow_and_invalid_addresses_even_when_confirmed() {
    for format in [FileFormat::IntelHex, FileFormat::SRecord] {
        let mut h = ask_harness(format);
        h.state_mut().0.accepted = true;
        for address in ["oops", "FFFFF001"] {
            h.state_mut().0.base = address.into();
            h.run();
            h.get_by_label_contains("entire image below 4 GiB");
            h.get_by_label("Export").click();
            h.run();
            assert_eq!(h.state().1, None);
        }
        h.state_mut().0.base = "0XFFFFF000".into();
        h.run();
        h.get_by_label("Export").click();
        h.run();
        assert_eq!(h.state().1, Some(ExportAction::Write(0xfffff000)));
    }
}

#[test]
fn export_report_keeps_actions_visible_with_many_findings_and_large_text() {
    use crate::theme::{self, ThemeKind};
    use le_core::maps::{MapDef, Origin, Pack};
    let dir = crate::services::extensions::tests::TempDir::new("export-preview");
    let root = dir.0.join("demo.ltproj");
    let original: Vec<u8> = (0..1_048_576).map(|i| ((i * 29 + i / 7) % 161 + 30) as u8).collect();
    let mut p = le_core::project::Project::create(&root, "Calibration", original.clone()).unwrap();
    let mut pack = Pack::new("Engine", Origin::User);
    let element = &p.manifest().elements[0].element_id;
    let mut working = original;
    for (i, name) in ["Boost target", "Air mass", "Torque request", "Injection duration"].into_iter().enumerate() {
        let at = 0x1020 + 0x1000 * i;
        let map = MapDef::new(name, element, at as u64, 12, 16, le_core::DataMode::U8);
        for v in &mut working[at..at + 96] {
            *v += 5;
        }
        pack.maps.push(map);
    }
    working[0x1020] = 255;
    working[0x4021] = 255;
    working[0x5000..0x5004].fill(0);
    p.save_pack(pack).unwrap();
    drop(p);
    for (kind, width, height, text, shot) in [
        (ThemeKind::Light, 1170., 832., 13.5, "export-review"),
        (ThemeKind::Dark, 1080., 780., 13.5, "export-dark"),
        (ThemeKind::HighContrast, 460., 460., 17., "export-compact"),
    ] {
        let mut app = crate::tests::app(&egui::Context::default());
        app.settings.theme = kind;
        app.settings.font_size = text;
        assert!(app.load_project(crate::ProjectTarget::Open(root.clone())));
        app.grid.commit(le_core::edit::Proposal::bytes(&app.grid.image, 0, &working, "preview").unwrap());
        let file = if width < 600. {
            std::path::PathBuf::from(format!("{}.bin", "long project name ".repeat(10)))
        } else {
            std::path::PathBuf::from("Calibration/Exports/Calibration V3.bin")
        };
        let mut ask = ExportAsk::for_document(file, FileFormat::Binary, &app.grid, app.project.as_ref().unwrap());
        if width < 600. {
            ask.cannot_check = vec!["Unverified checksum block".into(); 24];
        }
        app.tools.export_ask = Some(ask);
        let mut h = egui_kittest::Harness::builder()
            .with_size([width, height])
            .with_max_steps(50)
            .with_context_setup(move |ctx| {
                theme::apply(ctx);
                theme::apply_look(ctx, kind, text);
            })
            .build_ui_state(|ui, app: &mut crate::EditorWindow| app.frame(ui, None), app);
        h.run();
        h.get_by_label_contains("388 changed bytes  ·  4 changed maps");
        if width > 600. {
            h.get_by_label("Values at a storage limit (2)").click();
            h.run();
            h.get_by_label("0x00001020");
        }
        h.get_by_label(CHECKSUM_ACCEPT).click();
        h.run();
        assert!(h.state().tools.export_ask.as_ref().unwrap().accepted);
        #[cfg(feature = "render-tests")]
        if let Some(folder) = std::env::var_os("LT_RENDER_DIR") {
            h.render().unwrap().save(Path::new(&folder).join(format!("{shot}.png"))).unwrap();
        }
        for control in ["Export", "Cancel", "Close export"] {
            let rect = h.get_by_label(control).rect();
            assert!(rect.left() >= 0. && rect.right() <= width && rect.top() >= 0. && rect.bottom() <= height, "{shot} {control} {rect:?}");
        }
        h.get_by_label("Cancel").click();
        h.run();
        assert!(h.state().tools.export_ask.is_none());
        assert!(h.state().project.as_ref().unwrap().receipts().unwrap().is_empty());
    }
}

#[test]
fn preflight_uses_project_original_and_offsets_cancel_the_export() {
    use le_core::maps::{MapDef, Origin, Pack};
    let dir = crate::services::extensions::tests::TempDir::new("preflight");
    let mut project = le_core::project::Project::create(&dir.0.join("p.ltproj"), "p", vec![10; 4096]).unwrap();
    let mut pack = Pack::new("User", Origin::User);
    pack.maps.push(MapDef::new("Trim", &project.manifest().elements[0].element_id, 64, 1, 1, le_core::DataMode::U8));
    let id = pack.pack_id.clone();
    project.save_pack(pack).unwrap();
    // A comparison window can replace the grid's baseline. The file being
    // compared here is identical to the edits, unlike the project Original.
    let mut working = vec![10; 4096];
    working[64] = 255;
    let grid = crate::grid::HexGrid::new(le_core::Image::new(working));
    let file = dir.0.join("out.bin");
    let mut h = ask_harness(FileFormat::Binary);
    h.state_mut().0 = ExportAsk::for_document(file.clone(), FileFormat::Binary, &grid, &project);
    h.run();
    h.get_by_label("Pre-export checks");
    h.get_by_label_contains("1 changed byte  ·  1 changed map");
    h.get_by_label("Values at a storage limit (1)").click();
    h.run();
    h.get_by_label_contains("Trim · row 1, column 1");
    #[cfg(feature = "render-tests")]
    if let Some(folder) = std::env::var_os("LT_RENDER_DIR") {
        h.render().expect("renderer").save(Path::new(&folder).join("pre-export-checks.png")).unwrap();
    }
    h.get_by_label("0x00000040").click();
    h.run();
    assert_eq!(h.state().1, Some(ExportAction::Inspect(64)));
    assert!(!file.exists());
    assert!(project.receipts().unwrap().is_empty());
    assert!(h.state().0.matches(&grid, &project));
    project.set_pack_enabled(&id, false).unwrap();
    assert!(!h.state().0.matches(&grid, &project), "a definition change invalidates the review");
    let review = preflight::review(&project, grid.image.data()).unwrap();
    assert_eq!((review.changed_maps, review.unmapped_bytes), (0, 1));
    assert!(preflight::review(&project, &[1, 2]).is_err());
}

#[test]
fn export_shows_what_the_checksums_window_found_and_still_warns() {
    let mut h = ask_harness(FileFormat::Binary);
    h.run();
    assert!(h.query_by_label_contains("checksum blocks defined").is_none(), "nothing defined, nothing said");
    h.state_mut().0.checksums = Some("The checksum blocks defined in the Checksums window: 1 wrong.".into());
    h.run();
    h.get_by_label_contains("Checksums window: 1 wrong");
    h.get_by_label_contains("Checks only cover the reported blocks");
}

#[test]
fn export_waits_for_the_checksum_confirmation() {
    let mut h = ask_harness(FileFormat::IntelHex);
    h.run();
    h.run();
    h.get_by_label_contains("Checksums are not calculated");
    // Export does nothing until the responsibility box is ticked.
    h.get_by_label("Export").click();
    h.run();
    assert!(h.state().1.is_none());
    h.get_by_label("Data address (hex)").click();
    h.run();
    h.get_by_label("Data address (hex)").type_text("8000");
    h.run();
    h.get_by_label(CHECKSUM_ACCEPT).click();
    h.run();
    assert!(h.state().0.accepted);
    h.get_by_label("Export").click();
    h.run();
    assert_eq!(h.state().1, Some(ExportAction::Write(0x8000)), "base {:?}", h.state().0.base);
}

#[test]
fn cancel_writes_nothing() {
    let mut h = ask_harness(FileFormat::Binary);
    h.run();
    h.run();
    assert!(h.query_by_label("Data address (hex)").is_none(), "a binary has no address");
    h.get_by_label("Cancel").click();
    h.run();
    assert_eq!(h.state().1, Some(ExportAction::Cancel));
}

#[test]
fn an_export_is_written_and_recorded() {
    let dir = temp_dir("record");
    let mut project = le_core::project::Project::create(&dir.join("e.ltproj"), "e", vec![3u8; 256]).unwrap();
    let bytes = project.working(0).unwrap().to_vec();
    let path = dir.join("e.s19");
    let note = export_and_record(
        Some(&mut project),
        &path,
        &bytes,
        ExportOptions { format: FileFormat::SRecord, base: 0x1000, include_gaps: false },
        "tester",
        &[],
    );
    assert!(note.contains("checksums not checked") && !note.contains("not recorded"), "{note}");
    let receipts = project.receipts().unwrap();
    assert_eq!(receipts.len(), 1);
    let r = &receipts[0];
    assert_eq!(
        (r.format.as_str(), r.base_address, r.checksums.as_str(), r.user.as_str()),
        ("Motorola S-record", 0x1000, "not checked", "tester")
    );
    assert_eq!(r.version_id, project.root_version_id());
    assert_eq!(read_image(&path, 256).unwrap().bytes, bytes);
    drop(project);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Exercise the same decode, project, version and export path as the editor.
fn check_sparse_round_trip(format: FileFormat) {
    use le_core::formats::{Block, FormatInfo, HexStart};
    let dir = temp_dir("sparse");
    let mut layout = Layout::new(format, 0x1000, 0);
    layout.blocks = vec![Block { start: 0x1000, len: 2 }, Block { start: 0x1006, len: 2 }];
    match &mut layout.info {
        FormatInfo::IntelHex(h) => h.start = Some(HexStart::Linear(0x1006)),
        FormatInfo::SRecord(s) => s.start = Some(0x1006),
        _ => unreachable!(),
    }
    let bytes = [1, 2, 255, 255, 255, 255, 3, 4];
    let input = dir.join("in.txt");
    let output = dir.join("out.txt");
    std::fs::write(&input, formats::write(&bytes, &layout).unwrap()).unwrap();
    let image = read_image(&input, 0).unwrap();
    assert_eq!(image.bytes, bytes);
    let root = dir.join("sparse.ltproj");
    let mut project =
        le_core::project::Project::create_with_layout(&root, "test", image.bytes, Some(image.layout), Default::default()).unwrap();
    project.save_version(Default::default()).unwrap();
    drop(project);
    let mut project = le_core::project::Project::open(&root).unwrap();
    let grid = crate::grid::HexGrid::new(le_core::Image::new(project.working(0).unwrap().to_vec()));
    let mut ask = ExportAsk::for_document(output.clone(), format, &grid, &project);
    assert_eq!(ask.base, "1000");
    assert_eq!(ask.entry, Some(0x1006));
    assert_eq!(ask.ranges, 2);
    let options = ask.options(u32::from_str_radix(&ask.base, 16).unwrap());
    let note = export_and_record(Some(&mut project), &output, grid.image.data(), options, "tester", &[]);
    assert!(note.starts_with("exported"), "{note}");
    // Independently check the records, including checksum, address and
    // entry point. A symmetric parser/writer bug cannot hide behind a re-read.
    let expected = match format {
        FileFormat::IntelHex => ":020000040000FA\n:021000000102EB\n:021006000304E1\n:0400000500001006E1\n:00000001FF\n",
        FileFormat::SRecord => "S307000010000102E5\nS307000010060304DB\nS5030002FA\nS70500001006E4\n",
        FileFormat::Binary => unreachable!(),
    };
    assert_eq!(std::fs::read_to_string(&output).unwrap().replace("\r\n", "\n"), expected);
    let out = read_image(&output, 8).unwrap();
    assert_eq!(out.bytes, bytes);
    let mut edited = bytes;
    edited[2] = 7;
    let note = export_and_record(Some(&mut project), &output, &edited, options, "tester", &[]);
    assert!(note.contains("gap contains edits"), "{note}");
    assert_eq!(project.receipts().unwrap().len(), 1);
    assert_eq!(read_image(&output, 8).unwrap(), out);
    ask.include_gaps = true;
    let note = export_and_record(Some(&mut project), &output, &edited, ask.options(0x2000), "tester", &[]);
    assert!(note.starts_with("exported"), "{note}");
    let dense = read_image(&output, 8).unwrap();
    assert_eq!(dense.layout.blocks, vec![Block { start: 0x2000, len: 8 }]);
    assert_eq!(dense.bytes, edited);
    assert_eq!(dense.layout.entry_point(), Some(0x1006));
    drop(project);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((out.layout.blocks, out.layout.info), (layout.blocks, layout.info));
}

#[test]
fn review_hex_preserves_occupied_addresses_and_entry_point() {
    check_sparse_round_trip(FileFormat::IntelHex);
}

#[test]
fn review_srecord_preserves_occupied_addresses_and_entry_point() {
    check_sparse_round_trip(FileFormat::SRecord);
}

#[test]
fn text_export_requires_a_base_without_metadata_and_consent_for_edited_gaps() {
    let mut h = ask_harness(FileFormat::IntelHex);
    h.state_mut().0.accepted = true;
    h.run();
    h.get_by_label_contains("No saved record layout");
    h.get_by_label("Export").click();
    h.run();
    assert_eq!(h.state().1, None);

    // Layout metadata is fixed when opening each review.
    let mut h = ask_harness(FileFormat::IntelHex);
    let ask = &mut h.state_mut().0;
    ask.accepted = true;
    ask.base = "1000".into();
    ask.ranges = 2;
    ask.preview = vec![(0, 2), (4094, 2)];
    ask.changed_gap = true;
    h.run();
    h.run();
    h.get_by_label_contains("A gap contains edits");
    h.get_by_label("Export").click();
    h.run();
    assert_eq!(h.state().1, None);
    h.get_by_label("Include gaps and write every byte").click();
    h.run();
    h.run();
    assert!(h.state().0.include_gaps);
    h.get_by_label("Export").click();
    h.run();
    assert_eq!(h.state().1, Some(ExportAction::Write(0x1000)));
}

#[test]
fn importing_a_text_version_does_not_reuse_an_identical_binary_with_no_layout() {
    let dir = crate::services::extensions::tests::TempDir::new("layout-import");
    let root = dir.0.join("p.ltproj");
    let path = dir.0.join("version.hex");
    std::fs::write(&path, ":021000000102EB\n:021006000304E1\n:0400000500001006E1\n:00000001FF\n").unwrap();
    let mut p = le_core::project::Project::create(&root, "p", vec![1, 2, 255, 255, 255, 255, 3, 4]).unwrap();
    let mut wizard = crate::project::drop_in::ImportWizard::with_fixture(&p, &path, 0).unwrap();
    assert!(wizard.duplicate.is_none());
    let version = wizard.finish(&mut p).unwrap().id;
    assert!(p.working_layout(0).is_none());
    p.switch_working_copy(&version).unwrap();
    drop(p);
    let p = le_core::project::Project::open(&root).unwrap();
    let layout = p.working_layout(0).unwrap();
    assert_eq!(layout.entry_point(), Some(0x1006));
    assert_eq!(layout.blocks.len(), 2);
    let wizard = crate::project::drop_in::ImportWizard::with_fixture(&p, &path, 0).unwrap();
    assert_eq!(wizard.duplicate.unwrap().0, version);
}

#[test]
fn readback_refuses_mutated_binary_text_and_address_layout() {
    let dir = crate::services::extensions::tests::TempDir::new("verify-bytes");
    let path = dir.0.join("out");
    let bytes = [1, 2, 3, 4];
    for format in [FileFormat::Binary, FileFormat::IntelHex, FileFormat::SRecord] {
        let opts = ExportOptions { format, base: 0, include_gaps: false };
        let (layout, len) = opts.write(&path, &bytes, None).unwrap();
        assert_eq!(readback(&path, &bytes, &layout, len).unwrap().0, bytes);
        opts.write(&path, &[1, 2, 3, 5], None).unwrap();
        assert!(readback(&path, &bytes, &layout, len).is_err());
        if format != FileFormat::Binary {
            ExportOptions { base: 0x8000, ..opts }.write(&path, &bytes, None).unwrap();
            assert!(readback(&path, &bytes, &layout, len).is_err());
        }
    }
}
