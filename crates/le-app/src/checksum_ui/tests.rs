use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use le_core::Image;
use le_services::ServiceRegistry;

#[test]
fn the_multipoint_index_names_the_multipoint_preset() {
    assert_eq!(presets()[MULTIPOINT_INDEX].1, Algorithm::MULTIPOINT);
}

/// "123456789" at 0x10 in a 64-byte file, the window open.
/// What the window is given to name providers.
#[derive(Default)]
struct Svc {
    registry: ServiceRegistry,
    names: std::collections::BTreeMap<String, String>,
}

type State = (HexGrid, ChecksumWindow, Svc);

fn harness() -> Harness<'static, State> {
    harness_with(Svc::default())
}

fn harness_with(svc: Svc) -> Harness<'static, State> {
    let mut bytes = vec![0u8; 0x40];
    bytes[0x10..0x19].copy_from_slice(b"123456789");
    let grid = HexGrid::new(Image::new(bytes));
    let win = ChecksumWindow { open: true, ..Default::default() };
    let mut h = crate::test_harness().with_size([900.0, 700.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (grid, win, svc): &mut State| {
            win.show(ui.ctx(), grid, None, Providers::new(&svc.registry, &svc.names));
        },
        (grid, win, svc),
    );
    h.run();
    h.run();
    h
}

type ProjectState = (HexGrid, ChecksumWindow, Svc, Project);

fn project_settings(root: &std::path::Path, read_only: bool) -> Harness<'static, ProjectState> {
    let mut project = Project::create(root, "Settings", vec![0; 64]).unwrap();
    let mut file = ChecksumsFile::new();
    file.blocks.push(Block::new(
        "Example",
        presets()[0].1.clone(),
        std::iter::once(0..8).collect(),
        Storage { offset: 8, order: Order::Big, with_complement: false },
    ));
    project::checksums::save(root, &file).unwrap();
    if read_only {
        project.close();
        project = Project::open_read_only(root).unwrap();
    }
    let mut grid = crate::app::session::project_grid(&project, 1.);
    grid.select_ranges(vec![0x10..0x19]);
    let mut win = ChecksumWindow { open: true, ..Default::default() };
    win.load(Some(&project));
    win.set_clean_form(Form { storage: "19".into(), ..Default::default() });
    let mut h = crate::test_harness().with_size([1000., 800.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (grid, win, svc, project): &mut ProjectState| {
            win.show(ui.ctx(), grid, Some(project), Providers::new(&svc.registry, &svc.names));
        },
        (grid, win, Svc::default(), project),
    );
    h.run();
    h.run();
    h
}

#[test]
fn read_only_settings_allow_verification_but_no_block_changes() {
    let dir = crate::services::extensions::tests::TempDir::new("checksum-reader");
    let root = dir.0.join("Test.ltproj");
    let mut h = project_settings(&root, true);
    let original = project::checksums::load(&root).unwrap();
    assert!(!h.state().3.is_writable());
    h.get_by_label_contains("Read-only project");
    for label in ["Add block over 10–18", "Edit", "Remove"] {
        assert!(h.query_by_label(label).is_none_or(|button| button.accesskit_node().is_disabled()), "{label}");
    }
    h.get_by_label("Verify").click();
    h.run();
    let (grid, win, _, _) = h.state();
    assert_eq!(win.current(grid).unwrap().len(), 1);
    assert_eq!(win.file, original);
    assert!(!win.blocks_saved);
    assert_eq!(project::checksums::load(&root).unwrap(), original);
}

#[test]
fn pending_block_edit_rechecks_write_access_before_saving_or_removing() {
    let dir = crate::services::extensions::tests::TempDir::new("checksum-lost-access");
    let root = dir.0.join("Test.ltproj");
    let mut h = project_settings(&root, false);
    let original = project::checksums::load(&root).unwrap();
    h.get_by_label("Edit").click();
    h.run();
    assert!(!h.get_by_label("Save block").accesskit_node().is_disabled());
    let (grid, win, svc, project) = h.state_mut();
    assert!(!win.has_pending_changes(), "viewing a block alone must not prevent closing");
    win.form.ranges.push_str(", A-B");
    assert!(win.has_pending_changes());
    win.form.ranges.clone_from(&win.clean_form.ranges);
    assert!(!win.has_pending_changes(), "restoring the original fields clears the draft");
    win.form.name = "Changed".into();
    // A click may already be queued when the same element becomes read-only.
    *project = Project::open_read_only(&root).unwrap();
    win.add_block(grid, Providers::new(&svc.registry, &svc.names), Some(project));
    assert!(win.has_pending_changes(), "a failed save must keep the draft");
    assert_eq!(win.file, original);
    assert_eq!(project::checksums::load(&root).unwrap(), original);
    win.remove(&original.blocks[0].id, Some(project));
    assert_eq!(win.file, original);
    assert!(!win.blocks_saved);
    assert_eq!(project::checksums::load(&root).unwrap(), original);
    h.run();
    assert!(h.query_by_label("Save block").is_none_or(|button| button.accesskit_node().is_disabled()));
    h.get_by_label("Cancel changes").click();
    h.run();
    assert!(!h.state().1.has_pending_changes());
    assert_eq!(project::checksums::load(&root).unwrap(), original);
}

#[test]
fn block_form_fits_a_narrow_view_and_preserves_the_selected_range() {
    use crate::theme::{self, ThemeKind};
    let mut h = harness();
    h.state_mut().0.select_ranges(vec![0x10..0x19]);
    h.state_mut().1.form.storage = "19".into();
    h.run();
    h.get_by_label("Add block over 10–18").click();
    h.run();
    for (size, look) in [([820., 640.], ThemeKind::Dark), ([380., 660.], ThemeKind::Light)] {
        h.set_size(size.into());
        theme::apply_look(&h.ctx, look, theme::BODY_SIZE);
        h.run();
        let screen = h.ctx.content_rect();
        for label in ["Verify", "Correct", "Remove", "Checksum algorithm", "After selection", "Add block over 10–18"] {
            let rect = h.get_by_label(label).rect();
            assert!(screen.contains_rect(rect), "{label} at {rect:?} must fit in {screen:?}");
        }
        // A scrolled button may have an on-screen rectangle but still be clipped.
        assert!(h.output().shapes.iter().any(|paint| {
            matches!(&paint.shape, egui::Shape::Text(t)
                if t.galley.text() == "Add block over 10–18" && paint.clip_rect.contains_rect(t.visual_bounding_rect()))
        }));
        #[cfg(feature = "render-tests")]
        if let Some(out) = std::env::var_os("LT_RENDER_DIR") {
            h.render().unwrap().save(PathBuf::from(out).join(format!("checksums-{look:?}.png"))).unwrap();
        }
    }
}

#[test]
fn define_verify_correct_and_undo() {
    let mut h = harness();
    assert_eq!(h.state().1.status_text(&h.state().0), "no checksum blocks");
    h.get_by_label_contains("No checksum blocks");

    // Select the nine digits and define a CRC-32 stored LoHi just after them.
    h.state_mut().0.select_ranges(vec![0x10..0x19]);
    h.run();
    h.get_by_label("Checksum algorithm").click();
    h.run();
    h.get_by_label("CRC-32/ISO-HDLC").click();
    h.run();
    assert!(h.state().1.has_pending_changes(), "a new method alone is a draft");
    h.get_by_label("After selection").click();
    h.run();
    assert_eq!(h.state().1.form.storage, "19");
    h.get_by_label("Storage byte order").click();
    h.run();
    h.get_by_label("LoHi").click();
    h.run();
    h.get_by_label("Add block over 10–18").click();
    h.run();
    h.run();
    let (grid, win, _) = h.state();
    assert_eq!(win.file.blocks.len(), 1, "{:?}", win.problem);
    assert!(!win.has_pending_changes(), "the retained defaults after Add are not a draft");
    assert!(h.query_by_label("Cancel changes").is_none());
    assert_eq!(win.file.blocks[0].name, "CRC-32/ISO-HDLC");
    assert_eq!(win.file.blocks[0].storage, Storage { offset: 0x19, order: Order::Little, with_complement: false });
    assert_eq!(win.file.blocks[0].ranges, vec![(0x10..0x19).into()]);
    let before = grid.image.data().to_vec();

    h.get_by_label("Verify").click();
    h.run();
    assert_eq!(h.state().1.status_text(&h.state().0), "checksums: 1 wrong");
    h.get_by_label("wrong");

    h.get_by_label("Correct").click();
    h.run();
    let (grid, win, _) = h.state();
    assert_eq!(&grid.image.data()[0x19..0x1D], &0xCBF4_3926u32.to_le_bytes(), "the catalogue's check value, LoHi");
    assert_eq!(win.status_text(grid), "checksums OK");
    assert_eq!(win.export_state(grid).summary.map(|s| s.all_ok()), Some(true));
    h.run();
    h.get_by_label("OK");

    // One undo step puts every byte back, and the state is not a checked one any more.
    h.state_mut().0.undo();
    h.run();
    let (grid, win, _) = h.state();
    assert_eq!(grid.image.data(), &before[..]);
    assert_eq!(win.status_text(grid), "checksums changed, not checked");
    assert_eq!(win.export_state(grid).summary, None);
}

#[test]
fn a_sum_with_a_complement_and_removing_a_block() {
    let mut h = harness();
    h.state_mut().0.select_ranges(vec![0x10..0x19]);
    h.run();
    h.get_by_label("Stored as").click();
    h.run();
    h.get_by_label("negated (two's complement)").click();
    h.run();
    h.get_by_label("Name").click();
    h.run();
    h.get_by_label("Name").type_text("zero sum");
    h.run();
    h.get_by_label("Stored at (hex)").click();
    h.run();
    h.get_by_label("Stored at (hex)").type_text("20");
    h.run();
    h.get_by_label("Add block over 10–18").click();
    h.run();
    h.run();
    assert_eq!(
        h.state().1.file.blocks.first().map(|b| b.name.as_str()),
        Some("zero sum"),
        "{:?} {:?}",
        h.state().1.problem,
        h.state().1.form.storage
    );
    h.get_by_label("Correct").click();
    h.run();
    assert_eq!(h.state().0.image.data()[0x20], 0x23, "-0x1DD kept to 8 bits");
    h.get_by_label("Remove").click();
    h.run();
    assert!(h.state().1.file.blocks.is_empty());
}

#[test]
fn adding_without_a_valid_offset_says_why() {
    let mut h = harness();
    h.state_mut().0.select_ranges(vec![0x10..0x19]);
    h.run();
    h.get_by_label("Stored at (hex)").click();
    h.run();
    h.get_by_label("Stored at (hex)").type_text("zz");
    h.run();
    h.get_by_label("Add block over 10–18").click();
    h.run();
    h.run();
    assert!(h.state().1.file.blocks.is_empty());
    h.get_by_label("the storage offset is a hex number");
}

// ---- providers --------------------------------------------------------------------------

use le_core::checksum::{ChecksumRoutine, Input, MethodInfo};
use le_services::testing::FakeChecksum;
use le_services::{ProviderInfo, ProviderSource, ProviderState};
use std::sync::Arc;

fn extension(id: &str) -> ProviderInfo {
    ProviderInfo { id: id.into(), name: format!("{id} provider"), version: "2.5".into(), source: ProviderSource::Extension, contract: 1 }
}

/// Let the background jobs finish and the window take their answers.
fn settle(h: &mut Harness<'static, State>) {
    for _ in 0..600 {
        h.step();
        if !h.state().1.busy() {
            h.step();
            h.step();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the checksum job did not finish");
}

/// A routine that does what it is told, for the failure and correction paths.
struct Scripted {
    id: &'static str,
    compute: Result<Vec<u8>, String>,
    /// Writes `correct` gives: offset and bytes.
    writes: Vec<(usize, Vec<u8>)>,
    delay_ms: u64,
}

impl ChecksumRoutine for Scripted {
    fn info(&self) -> MethodInfo {
        MethodInfo {
            id: self.id.into(),
            version: "7".into(),
            name: "Scripted".into(),
            variants: vec![],
            covers: String::new(),
            storage_bytes: 2,
            needs_original: false,
            qualified: false,
        }
    }

    fn compute(&self, _input: &Input) -> Result<Vec<u8>, String> {
        std::thread::sleep(std::time::Duration::from_millis(self.delay_ms));
        self.compute.clone()
    }

    fn correct(&self, _input: &Input, storage: &[u8]) -> Result<Vec<(usize, Vec<u8>)>, String> {
        let mut writes = vec![(_input.block.storage.offset as usize, storage.to_vec())];
        writes.extend(self.writes.clone());
        Ok(writes)
    }
}

fn with_routine(id: &'static str, routine: impl ChecksumRoutine + 'static) -> Svc {
    let mut svc = Svc::default();
    svc.registry.add_checksum(extension(id), Arc::new(routine)).unwrap();
    svc
}

/// Define a block of the method `id` over 0x10..0x18, stored at 0x18, through the form.
fn add_method_block(h: &mut Harness<'static, State>, shown: &str) {
    h.state_mut().0.select_ranges(vec![0x10..0x18]);
    h.run();
    h.get_by_label("Checksum algorithm").click();
    h.run();
    // The provider's methods come after the long list of built-in ones.
    h.get_by_label_contains(shown).scroll_to_me();
    h.run();
    h.get_by_label_contains(shown).click();
    h.run();
    h.get_by_label("After selection").click();
    h.run();
    h.get_by_label("Add block over 10–17").click();
    h.run();
    h.run();
}

#[test]
fn the_method_list_names_each_methods_provider() {
    let mut svc = Svc::default();
    svc.registry.add_checksum(extension("fake-sum"), Arc::new(FakeChecksum::new("fake-sum", 2))).unwrap();
    svc.registry.add_checksum(extension("late"), Arc::new(FakeChecksum::new("late", 2))).unwrap();
    svc.registry.set_state("late", ProviderState::NeedsSignIn { message: "Sign in to Late first".into() });
    let mut h = harness_with(svc);
    h.get_by_label("Checksum algorithm").click();
    h.run();
    // Built-in methods are unchanged, and the provider's is named with where it comes from.
    h.get_by_label("CRC-32/ISO-HDLC");
    h.get_by_label("Fake fake-sum \u{2014} from extension fake-sum provider 2.5");
    // One that is not ready is listed, and cannot be picked.
    h.get_by_label_contains("Fake late \u{2014} from extension late provider 2.5 (needs sign-in)");
}

#[test]
fn a_providers_method_verifies_corrects_as_one_undo_step_and_is_recorded() {
    // Two writes: the value, and a balancing byte elsewhere.
    let mut h = harness_with(with_routine(
        "bal",
        Scripted { id: "bal", compute: Ok(vec![0xAA, 0xBB]), writes: vec![(0x30, vec![0x5A])], delay_ms: 0 },
    ));
    add_method_block(&mut h, "Scripted \u{2014} from extension bal provider 2.5");
    let (_, win, _) = h.state();
    assert_eq!(win.file.blocks.len(), 1, "{:?}", win.problem);
    assert_eq!(win.file.blocks[0].algorithm, Algorithm::Routine { id: "bal".into(), params: serde_json::Value::Null });
    assert_eq!(win.file.blocks[0].storage.offset, 0x18);
    h.get_by_label("Verify").click();
    settle(&mut h);
    assert_eq!(h.state().1.status_text(&h.state().0), "checksums: 1 wrong");
    let before = h.state().0.image.data().to_vec();

    h.get_by_label("Correct").click();
    settle(&mut h);
    let (grid, win, _) = h.state();
    assert_eq!(&grid.image.data()[0x18..0x1A], &[0xAA, 0xBB]);
    assert_eq!(grid.image.data()[0x30], 0x5A);
    assert_eq!(win.status_text(grid), "checksums OK");

    // The receipt knows who computed the block, at which version and contract.
    let state = win.export_state(grid);
    assert_eq!(state.methods.len(), 1);
    let m = &state.methods[0];
    assert_eq!((m.method_id.as_str(), m.method_version.as_str(), m.state.as_str()), ("bal", "7", "OK"));
    let p = m.provider.as_ref().unwrap();
    assert_eq!(
        (p.id.as_str(), p.version.as_str(), p.source.as_str(), p.contract, p.plugin_hash.as_deref()),
        ("bal", "2.5", "extension", 1, None)
    );

    // One undo step puts back both writes.
    h.state_mut().0.undo();
    h.run();
    assert_eq!(h.state().0.image.data(), &before[..]);
    assert_eq!(h.state().1.status_text(&h.state().0), "checksums changed, not checked");
}

#[test]
fn a_routine_that_errors_gives_a_block_error_with_its_message_and_writes_nothing() {
    let mut h = harness_with(with_routine(
        "bad",
        Scripted { id: "bad", compute: Err("Bad plugin: ran out of time (5 s)".into()), writes: vec![], delay_ms: 0 },
    ));
    add_method_block(&mut h, "Scripted");
    let before = h.state().0.image.data().to_vec();
    h.get_by_label("Verify").click();
    settle(&mut h);
    h.get_by_label_contains("failed: Bad plugin: ran out of time (5 s)");
    assert_eq!(h.state().1.status_text(&h.state().0), "checksums: 1 unknown", "a failure is never a pass");
    h.get_by_label("Correct").click();
    settle(&mut h);
    assert_eq!(h.state().0.image.data(), &before[..], "nothing written");
    assert!(!h.state().0.changes.can_undo());
    h.get_by_label_contains("not corrected: Scripted: failed: Bad plugin: ran out of time (5 s)");
}

#[test]
fn a_slow_provider_does_not_hold_up_the_window() {
    let mut h = harness_with(with_routine("slow", Scripted { id: "slow", compute: Ok(vec![0, 0]), writes: vec![], delay_ms: 400 }));
    add_method_block(&mut h, "Scripted");
    let started = std::time::Instant::now();
    h.get_by_label("Verify").click();
    h.step();
    assert!(started.elapsed() < std::time::Duration::from_millis(300), "the click returned at once");
    assert!(h.state().1.busy());
    assert_eq!(h.state().1.status_text(&h.state().0), "checking checksums…");
    settle(&mut h);
    assert!(!h.state().1.busy());
}

/// A block of a method the registry cannot give, put into the window by hand.
fn with_block_of(id: &str, svc: Svc) -> Harness<'static, State> {
    let mut h = harness_with(svc);
    let block = Block::new(
        "Boot block",
        Algorithm::Routine { id: id.into(), params: serde_json::Value::Null },
        vec![0x10..0x18],
        Storage { offset: 0x18, order: Order::Big, with_complement: false },
    );
    h.state_mut().1.file.blocks.push(block);
    h.run();
    h
}

#[test]
fn a_block_whose_provider_is_gone_says_why_and_never_counts_as_passing() {
    let mut h = with_block_of("gone/method", Svc::default());
    h.get_by_label("cannot be checked");
    h.get_by_label_contains("Boot block: cannot be checked: No checksum method gone/method is installed.");
    h.get_by_label("Verify").click();
    settle(&mut h);
    let (grid, win, _) = h.state();
    assert_eq!(win.status_text(grid), "checksums: 1 unknown");
    let state = win.export_state(grid);
    assert_eq!(state.summary.as_ref().map(|s| (s.all_ok(), s.unknown)), Some((false, 1)));
    assert!(matches!(&state.reports[0].status, Status::CannotCheck(why) if why.contains("gone/method")), "{:?}", state.reports);
    // The export confirmation names the block and the reason.
    assert_eq!(win.cannot_check(grid).len(), 1);
    assert!(win.cannot_check(grid)[0].starts_with("Boot block: cannot be checked: No checksum method gone/method"));
    // Correct leaves the file alone and says it could not.
    let before = grid.image.data().to_vec();
    h.get_by_label("Correct").click();
    settle(&mut h);
    assert_eq!(h.state().0.image.data(), &before[..]);
    h.get_by_label_contains("not corrected: Boot block: cannot be checked");
}

#[test]
fn a_provider_that_is_not_granted_or_not_ready_gives_its_own_reason() {
    // Left out when the services were put together (not granted, changed, incompatible).
    let mut svc = Svc::default();
    let reason = "16-bit additive checksum: not granted. Review its capabilities and grant them first.";
    svc.registry.note_unavailable(extension("sum16-checksum/sum16"), le_services::ServiceKind::Checksum, reason.into());
    let h = with_block_of("sum16-checksum/sum16", svc);
    h.get_by_label(&format!("Boot block: cannot be checked: {reason}"));

    // Registered, but it needs a sign-in first: the provider's state message, word for word.
    let mut svc = with_routine("late", FakeChecksum::new("late", 2));
    svc.registry.set_state("late", ProviderState::NeedsSignIn { message: "Open Plugins and sign in to Late".into() });
    let h = with_block_of("late", svc);
    h.get_by_label("Boot block: cannot be checked: late provider needs you to sign in: Open Plugins and sign in to Late");
}

#[test]
fn the_receipt_records_the_provider_of_each_block_it_used() {
    let dir = crate::services::extensions::tests::TempDir::new("receipt-methods");
    let mut project = le_core::project::Project::create(&dir.0.join("r.ltproj"), "r", vec![3u8; 256]).unwrap();
    let bytes = project.working(0).unwrap().to_vec();
    let used = ChecksumMethodUse {
        block: "Boot block".into(),
        method_id: "sum16-checksum/sum16".into(),
        method_version: "1.0.0".into(),
        state: "OK".into(),
        provider: Some(
            ProviderInfo {
                id: "sum16-checksum/sum16".into(),
                name: "Sum16".into(),
                version: "1.0.0".into(),
                source: ProviderSource::Plugin { hash: "abc123".into() },
                contract: 1,
            }
            .record(),
        ),
    };
    crate::project::formats_io::export_and_record(
        Some(&mut project),
        &dir.0.join("o.bin"),
        &bytes,
        crate::project::formats_io::ExportOptions { format: le_core::formats::FileFormat::Binary, base: 0, include_gaps: false },
        "t",
        std::slice::from_ref(&used),
    );
    let receipt = project.receipts().unwrap().remove(0);
    assert_eq!(receipt.checksum_methods, vec![used]);
    let text = std::fs::read_to_string(dir.0.join("r.ltproj").join("receipts.json")).unwrap();
    assert!(
        text.contains("\"checksumMethods\"") && text.contains("\"pluginHash\": \"abc123\"") && text.contains("\"contract\": 1"),
        "{text}"
    );
    // An export with none writes no such key: older readers see the file as before.
    crate::project::formats_io::export_and_record(
        Some(&mut project),
        &dir.0.join("p.bin"),
        &bytes,
        crate::project::formats_io::ExportOptions { format: le_core::formats::FileFormat::Binary, base: 0, include_gaps: false },
        "t",
        &[],
    );
    let text = std::fs::read_to_string(dir.0.join("r.ltproj").join("receipts.json")).unwrap();
    assert_eq!(text.matches("checksumMethods").count(), 1);
    drop(project);
}

/// The real example plugin, granted, in a plugins window: its checksum
/// method is offered, verifies and corrects a block, and is recorded with
/// the plugin's version, hash and contract.
#[test]
fn the_sum16_example_plugin_works_like_a_built_in_method() {
    let dir = crate::services::extensions::tests::TempDir::new("sum16-window");
    le_ext::examples::install(&dir.0.join("plugins"), &["sum16-checksum"]).unwrap();
    let mut plugins = crate::services::plugins::PluginsWindow::with_paths(
        dir.0.join("plugins"),
        None,
        Some(dir.0.join("grants.json")),
        le_ext::Limits::default(),
    );
    plugins.rescan();
    plugins.finish_checks();
    plugins.grant_everything();
    let providers = plugins.providers();
    let svc = Svc { registry: providers.registry.clone(), names: providers.plugin_names.clone() };
    let mut h = harness_with(svc);
    add_method_block(&mut h, "16-bit additive sum (big-endian) \u{2014} from plugin 16-bit additive checksum 1.0.0");
    assert_eq!(h.state().1.file.blocks.len(), 1, "{:?}", h.state().1.problem);
    assert_eq!(
        h.state().1.file.blocks[0].algorithm,
        Algorithm::Routine { id: "sum16-checksum/sum16".into(), params: serde_json::Value::Null }
    );
    h.get_by_label("Verify").click();
    settle(&mut h);
    assert_eq!(h.state().1.status_text(&h.state().0), "checksums: 1 wrong");
    h.get_by_label("Correct").click();
    settle(&mut h);
    let (grid, win, _) = h.state();
    // "12345678" as big-endian words: 3132 + 3334 + 3536 + 3738.
    assert_eq!(&grid.image.data()[0x18..0x1A], &[0xD0, 0xD4]);
    assert_eq!(win.status_text(grid), "checksums OK");
    let m = &win.export_state(grid).methods[0];
    let p = m.provider.as_ref().unwrap();
    assert_eq!((m.method_id.as_str(), m.method_version.as_str(), m.state.as_str()), ("sum16-checksum/sum16", "1.0.0", "OK"));
    assert_eq!((p.source.as_str(), p.version.as_str(), p.contract), ("plugin", "1.0.0", 1));
    assert!(p.plugin_hash.as_deref().is_some_and(|h| h.len() == 64), "{:?}", p.plugin_hash);

    // The plugin is revoked or removed: the block can no longer be checked, and says why.
    let svc = Svc { registry: ServiceRegistry::new(), names: Default::default() };
    let mut again = harness_with(svc);
    let block = h.state().1.file.blocks[0].clone();
    again.state_mut().1.file.blocks.push(block);
    again.run();
    again.get_by_label_contains("cannot be checked: No checksum method sum16-checksum/sum16 is installed.");
}

#[test]
fn emitted_bytes_decide_local_and_provider_receipts_for_each_format() {
    use crate::project::formats_io::{ExportOptions, Readback, write_checked};
    use le_core::formats::FileFormat;
    let dir = crate::services::extensions::tests::TempDir::new("receipt-check");
    let mut input = vec![0; 64];
    input[..4].copy_from_slice(&[1, 2, 3, 4]);
    let mut project = Project::create(&dir.0.join("p.ltproj"), "p", input.clone()).unwrap();
    let mut file = ChecksumsFile::new();
    for (name, algorithm, offset) in
        [("sum", presets()[0].1.clone(), 4), ("provider", Algorithm::Routine { id: "fake".into(), params: serde_json::Value::Null }, 6)]
    {
        file.blocks.push(Block::new(name, algorithm, vec![0..4], Storage { offset, order: Order::Big, with_complement: false }));
    }
    project::checksums::save(project.root(), &file).unwrap();
    let svc = with_routine("fake", FakeChecksum::new("fake", 2));
    let checks = ExportChecks::capture(&project, Providers::new(&svc.registry, &svc.names)).unwrap();
    let corrected = checks.corrected(&input).unwrap();
    assert_eq!(&corrected[4..8], &[10, 0, 0xab, 0xab]);
    for (i, format) in [FileFormat::Binary, FileFormat::IntelHex, FileFormat::SRecord].into_iter().enumerate() {
        let path = dir.0.join(format!("file{i}"));
        let note = write_checked(
            Some(&mut project),
            &path,
            &corrected,
            ExportOptions { format, base: 0, include_gaps: false },
            "operator",
            Readback { checks: Some(&checks), before: Some(&input), ..Default::default() },
        );
        assert!(note.contains("corrected and rechecked"), "{note}");
        let receipt = project.receipts().unwrap().pop().unwrap();
        assert_eq!(receipt.checksums, "corrected and rechecked");
        assert_eq!(receipt.checksum_methods.len(), 2);
        assert_eq!(receipt.checksum_methods[0].method_version, checksum::MODULE_VERSION);
        assert_eq!(receipt.checksum_methods[1].provider.as_ref().unwrap().id, "fake");
        assert_eq!(receipt.file_sha256, project::fsio::sha256_hex(&std::fs::read(path).unwrap()));
        assert_eq!(receipt.image_sha256, project::fsio::sha256_hex(&corrected));
        assert_eq!(project.working(0).unwrap(), input);
    }
    let summary = project::receipts::checksum_summary;
    assert_eq!(summary(&checks.verify(&input, None)), "failed");
    assert_eq!(summary(&checks.verify(&corrected, None)), "verified");
    let unavailable = ExportChecks::capture(&project, Providers::new(&ServiceRegistry::default(), &svc.names)).unwrap();
    assert_eq!(summary(&unavailable.verify(&corrected, None)), "not checked");
    assert!(unavailable.corrected(&input).is_err());
    assert!(!checks.matches(&unavailable));
}

#[test]
fn export_only_correction_leaves_grid_and_saved_version_intact() {
    use crate::project::formats_io::ExportAsk;
    use le_core::formats::FileFormat;
    let dir = crate::services::extensions::tests::TempDir::new("export-copy");
    let root = dir.0.join("copy.ltproj");
    let path = dir.0.join("corrected.bin");
    let mut input = vec![0; 4096];
    input[..4].copy_from_slice(&[1, 2, 3, 4]);
    drop(Project::create(&root, "p", input.clone()).unwrap());
    let mut config = ChecksumsFile::new();
    config.blocks.push(Block::new(
        "sum",
        presets()[0].1.clone(),
        std::iter::once(0..4).collect(),
        Storage { offset: 4, order: Order::Big, with_complement: false },
    ));
    project::checksums::save(&root, &config).unwrap();
    let mut app = crate::tests::app(&egui::Context::default());
    assert!(app.load_project(crate::ProjectTarget::Open(root)));
    let p = app.project.as_ref().unwrap();
    let mut ask = ExportAsk::for_document(path.clone(), FileFormat::Binary, &app.grid, p);
    ask.local = Some(ExportChecks::capture(p, app.plugins.providers()).unwrap());
    app.tools.export_ask = Some(ask);
    let mut h = egui_kittest::Harness::builder()
        .with_size([1100., 1000.])
        .with_max_steps(64)
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, app: &mut crate::EditorWindow| app.frame(ui, None), app);
    h.run();
    h.get_by_label("Preview local checksum corrections").click();
    h.run();
    let start = std::time::Instant::now();
    while h.state().tools.export_ask.as_ref().unwrap().local_preview.is_none() {
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.step();
    }
    h.run();
    h.get_by_label("Use local corrections in the export only").click();
    h.run();
    h.get_by_label("I understand the limits of these checks and take responsibility").click();
    h.run();
    h.get_by_label("Export corrected copy").click();
    h.run();
    let app = h.state();
    assert!(app.tools.export_ask.is_none());
    let p = app.project.as_ref().unwrap();
    assert_eq!(p.working(0).unwrap(), input);
    assert_eq!(app.grid.image.data(), input);
    assert_eq!(std::fs::read(&path).unwrap()[4], 10);
    let receipt = p.receipts().unwrap().pop().unwrap();
    assert_eq!(receipt.checksums, "corrected and rechecked");
    assert_eq!(receipt.version_sha256, project::fsio::sha256_hex(&input));
    assert_eq!(receipt.image_sha256, project::fsio::sha256_hex(&std::fs::read(&path).unwrap()));
}

#[test]
fn pre_edit_warning_uses_actual_selection_and_excludes_storage() {
    let mut h = harness();
    let (grid, win, svc) = h.state_mut();
    grid.select_ranges(vec![0x10..0x19]);
    win.form.storage = "19".into();
    let providers = Providers::new(&svc.registry, &svc.names);
    win.add_block(grid, providers, None);
    grid.clear_selection();
    grid.cursor = 3;
    assert!(win.pre_edit_warning(grid, providers).is_none());
    win.warn_uncovered = true;
    assert!(win.pre_edit_warning(grid, providers).unwrap().contains("0x3"));
    grid.select_ranges(vec![0x10..0x12, 0x16..0x1a]);
    assert!(win.pre_edit_warning(grid, providers).is_none());
    grid.select_ranges(vec![0x10..0x12, 0x25..0x28]);
    assert!(win.pre_edit_warning(grid, providers).unwrap().contains("0x25"));
}

#[test]
fn provider_revocation_invalidates_results_and_pending_correction() {
    let mut h =
        with_block_of("bal", with_routine("bal", Scripted { id: "bal", compute: Ok(vec![0xA1, 0xA2]), writes: vec![], delay_ms: 0 }));
    h.get_by_label("Verify").click();
    settle(&mut h);
    assert!(h.state().1.current(&h.state().0).is_some());
    let ctx = h.ctx.clone();
    let (grid, win, svc) = h.state_mut();
    let before = grid.image.data().to_vec();
    svc.registry.set_state("bal", ProviderState::NeedsSignIn { message: "Revoked".into() });
    win.refresh(grid, None, Providers::new(&svc.registry, &svc.names));
    assert_eq!(win.status_text(grid), "checksums unchecked");
    assert!(win.export_state(grid).methods.is_empty());
    svc.registry.set_state("bal", ProviderState::Ready);
    win.correct(&ctx, grid, None, Providers::new(&svc.registry, &svc.names));
    assert!(win.busy());
    svc.registry.set_state("bal", ProviderState::NeedsSignIn { message: "Revoked".into() });
    settle(&mut h);
    let (grid, win, _) = h.state();
    assert_eq!(grid.image.data(), before.as_slice());
    assert!(!grid.changes.can_undo());
    assert!(win.problem.as_deref().unwrap().contains("provider changed"));
}

#[test]
fn repeat_changes_only_after_the_coverage_review_is_accepted() {
    use le_core::edit::{Op, Source};
    let mut h = harness();
    let (grid, win, svc) = h.state_mut();
    grid.select_ranges(vec![0x10..0x19]);
    win.form.storage = "19".into();
    let providers = Providers::new(&svc.registry, &svc.names);
    win.add_block(grid, providers, None);
    win.warn_uncovered = true;
    win.refresh(grid, None, providers);
    grid.move_cursor(0x10, false);
    grid.run_op(Op::SetRaw(7), Source::Current);
    grid.move_cursor(4, false);
    grid.run_op(Op::SetRaw(97), Source::Current);
    h.run();
    h.get_by_label("Cancel edit").click();
    h.run();
    let grid = &mut h.state_mut().0;
    grid.move_cursor(0x11, false);
    grid.repeat();
    assert_eq!(grid.image.data()[0x11], 7);
    grid.move_cursor(4, false);
    grid.run_op(Op::SetRaw(97), Source::Current);
    h.run();
    h.get_by_label("Apply once").click();
    h.run();
    let grid = &mut h.state_mut().0;
    grid.move_cursor(0x12, false);
    grid.repeat();
    assert_eq!(grid.image.data()[0x12], 97);
}

#[test]
fn actual_writes_are_reviewed_once_before_mutation() {
    let mut h = harness();
    let (grid, win, svc) = h.state_mut();
    grid.select_ranges(vec![0x10..0x19]);
    win.form.storage = "19".into();
    let providers = Providers::new(&svc.registry, &svc.names);
    win.add_block(grid, providers, None);
    win.warn_uncovered = true;
    win.refresh(grid, None, providers);
    grid.clear_selection();
    grid.cursor = 0x12;
    let p = Proposal::bytes(&grid.image, 0x18, &[7, 22, 0, 5], "map paste").unwrap();
    grid.commit(p.clone());
    assert!(!grid.changes.can_undo());
    h.run();
    h.get_by_label_contains("starting at 0x1B");
    h.get_by_label("Cancel edit").click();
    h.run();
    assert!(!h.state().0.changes.can_undo());
    h.state_mut().0.commit(p.clone());
    h.run();
    h.get_by_label("Apply once").click();
    h.run();
    let (grid, _, _) = h.state_mut();
    assert_eq!(&grid.image.data()[0x18..0x1c], &[7, 22, 0, 5]);
    grid.undo();
    assert_eq!(grid.image.data()[0x1b], 0);
    grid.commit(p);
    assert!(grid.coverage_review.is_some());
}

#[test]
fn reloading_the_same_method_id_discards_the_first_routines_answer() {
    let mut h = with_block_of("bal", with_routine("bal", Scripted { id: "bal", compute: Ok(vec![1, 2]), writes: vec![], delay_ms: 35 }));
    let ctx = h.ctx.clone();
    let (grid, win, svc) = h.state_mut();
    let before = grid.image.data().to_vec();
    win.correct(&ctx, grid, None, Providers::new(&svc.registry, &svc.names));
    *svc = with_routine("bal", Scripted { id: "bal", compute: Ok(vec![3, 4]), writes: vec![], delay_ms: 0 });
    settle(&mut h);
    let (grid, win, _) = h.state();
    assert_eq!(grid.image.data(), before.as_slice());
    assert!(win.current(grid).is_none());
    assert!(!grid.changes.can_undo());
}

#[test]
fn coverage_approval_expires_if_a_map_changes_in_another_window() {
    let dir = crate::services::extensions::tests::TempDir::new("coverage-packs");
    let mut project = Project::create(&dir.0.join("Test.ltproj"), "Test", vec![0; 64]).unwrap();
    let mut grid = crate::app::session::project_grid(&project, 1.);
    let mut win = ChecksumWindow::default();
    win.load(Some(&project));
    let svc = Svc::default();
    let providers = Providers::new(&svc.registry, &svc.names);
    grid.select_ranges(vec![0x10..0x19]);
    win.form.storage = "19".into();
    win.add_block(&grid, providers, Some(&project));
    win.warn_uncovered = true;
    win.refresh(&mut grid, Some(&project), providers);
    grid.commit(Proposal::bytes(&grid.image, 4, &[9], "map").unwrap());
    assert!(grid.coverage_review.is_some());
    project.save_pack(le_core::maps::Pack::new("Replacement", le_core::maps::Origin::User)).unwrap();
    win.review_edits(&egui::Context::default(), &mut grid, Some(&project), providers);
    assert!(grid.coverage_review.is_none());
    assert!(!grid.changes.can_undo());
    assert_eq!(grid.image.data()[4], 0);
}

#[test]
fn a_changed_block_keeps_the_draft_until_explicit_reload() {
    let dir = crate::services::extensions::tests::TempDir::new("checksum-peer-conflict");
    let root = dir.0.join("Test.ltproj");
    let mut h = project_settings(&root, false);
    h.get_by_label("Edit").click();
    h.run();
    let (grid, win, svc, project) = h.state_mut();
    win.form.name = "User draft".into();
    let mut saved = win.file.clone();
    saved.blocks[0].name = "Another window".into();
    project::checksums::save(&root, &saved).unwrap();
    win.refresh_from_peer(project, grid.element_index);
    win.add_block(grid, Providers::new(&svc.registry, &svc.names), Some(project));
    assert_eq!(project::checksums::load(&root).unwrap(), saved);
    assert_eq!(win.form.name, "User draft");
    h.run();
    assert!(h.get_by_label("Save block").accesskit_node().is_disabled());
    h.get_by_label("Reload block").click();
    h.run();
    assert_eq!(h.state().1.form.name, "Another window");
    assert!(!h.get_by_label("Save block").accesskit_node().is_disabled());
}

#[test]
fn typed_digits_advance_only_after_coverage_approval() {
    let mut h = harness();
    let (grid, win, svc) = h.state_mut();
    grid.select_ranges(vec![0x10..0x19]);
    win.form.storage = "19".into();
    let providers = Providers::new(&svc.registry, &svc.names);
    win.add_block(grid, providers, None);
    win.warn_uncovered = true;
    win.refresh(grid, None, providers);
    grid.move_cursor(4, false);
    grid.editing = true;
    assert!(!grid.type_nibble(0xA));
    assert!(!grid.type_nibble(0), "even an unchanged digit must wait");
    assert_eq!(grid.cursor, 4);
    assert_eq!(grid.image.data()[4], 0);
    h.run();
    h.get_by_label("Cancel edit").click();
    h.run();
    assert_eq!(h.state().0.cursor, 4);
    assert!(!h.state().0.changes.can_undo());
    for (digit, expected, cursor) in [(0xB, 0xB0, 4), (0xC, 0xBC, 5)] {
        assert!(!h.state_mut().0.type_nibble(digit));
        assert_eq!(h.state().0.cursor, 4);
        h.run();
        h.get_by_label("Apply once").click();
        h.run();
        assert_eq!(h.state().0.image.data()[4], expected);
        assert_eq!(h.state().0.cursor, cursor);
    }
    assert_eq!(h.state().0.changes.len(), 1);
}

#[test]
fn verify_requires_the_current_saved_blocks_and_preserves_the_draft() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Test.ltproj");
    let mut h = project_settings(&root, false);
    h.get_by_label("Edit").click();
    h.run();
    h.state_mut().1.form.name = "Unsaved".into();
    h.get_by_label("Verify").click();
    h.run();
    assert!(h.state().1.current(&h.state().0).is_some());
    let mut file = project::checksums::load(&root).unwrap();
    file.blocks.push(Block::new(
        "New",
        presets()[0].1.clone(),
        vec![16..22],
        Storage { offset: 22, order: Order::Big, with_complement: false },
    ));
    project::checksums::save(&root, &file).unwrap();
    h.get_by_label("Verify").click();
    h.run();
    assert_eq!(h.state().1.status_ok(&h.state().0), None);
    h.get_by_label("Reload settings").click();
    h.run();
    h.run();
    assert_eq!(h.state().1.form.name, "Unsaved");
    h.get_by_label("Verify").click();
    h.run();
    assert_eq!(h.state().1.current(&h.state().0).unwrap().len(), 2);
}

#[test]
fn unsaved_block_fields_disable_edit_until_cancelled() {
    let d = tempfile::tempdir().unwrap();
    let mut h = project_settings(&d.path().join("T.ltproj"), false);
    h.get_by_label("Edit").click();
    h.run();
    h.state_mut().1.form.name = "Draft".into();
    h.run();
    assert!(h.get_by_label("Edit").accesskit_node().is_disabled());
    assert_eq!(h.state().1.form.name, "Draft");
    h.get_by_label("Cancel changes").click();
    h.run();
    h.run();
    assert!(!h.get_by_label("Edit").accesskit_node().is_disabled());
}

#[test]
fn disjoint_coverage_names_the_ranges_and_preserves_the_gap() {
    let mut h = harness();
    h.state_mut().0.select_ranges(vec![0x10..0x12, 0x17..0x19]);
    h.state_mut().1.form.storage = "19".into();
    h.run();
    h.get_by_label("Add block over 2 ranges").click();
    h.run();
    let saved = &h.state().1.file.blocks[0].ranges;
    assert_eq!(saved.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>(), [(16, 18), (23, 25)]);
}
#[test]
fn unavailable_routine_is_named_and_requires_a_replacement() {
    let mut h = with_block_of("gone/method", Svc::default());
    h.get_by_label("Edit").click();
    h.run();
    assert_eq!(h.get_by_label("Checksum algorithm").accesskit_node().value(), Some("Unavailable · gone/method".to_owned()));
    assert!(h.get_by_label("Save block").accesskit_node().is_disabled());
}

// ---- the calculator ---------------------------------------------------------------------

/// Let the calculation finish and draw its results.
fn calculated(h: &mut Harness<'static, State>) {
    for _ in 0..600 {
        h.step();
        if !h.state().1.calculator.busy() {
            // The spinner and the scroll area take a few frames to come to rest.
            h.run_steps(8);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the calculation did not finish");
}

/// The nine digits selected, with these bytes written elsewhere, and the calculator opened.
fn calculator(writes: &[(usize, &[u8])]) -> Harness<'static, State> {
    let mut h = harness();
    let (grid, _, _) = h.state_mut();
    for (at, bytes) in writes {
        for (i, b) in bytes.iter().enumerate() {
            grid.image.set_byte(at + i, *b);
        }
    }
    grid.select_ranges(vec![0x10..0x19]);
    h.run();
    h.get_by_label("Calculator…").click();
    h.run_steps(2);
    calculated(&mut h);
    h
}

#[test]
fn a_calculator_match_fills_in_a_block_that_verifies_after_review() {
    // The negated 16-bit sum of bytes, -01DD = FE23, stored LoHi.
    let mut h = calculator(&[(0x30, &[0x23, 0xFE])]);
    h.get_by_label("CBF43926");
    h.get_by_label("01DD");
    assert!(h.query_all_by_label("9 bytes is not a whole number of 2-byte words").count() >= 3);
    h.get_by_label("LoHi, negated (two's complement)");
    // Something else is selected by the time the match is used: the block keeps the calculated range.
    h.state_mut().0.select_ranges(vec![0..4]);
    h.run();
    h.get_by_label("Use 16-bit sum of bytes at 30").click();
    h.run();
    h.run();
    let win = &h.state().1;
    assert!(win.file.blocks.is_empty(), "nothing is added before the review");
    assert!(win.has_pending_changes());
    assert_eq!((win.form.ranges.as_str(), win.form.storage.as_str(), win.form.preset), ("10-18", "30", 1));
    assert_eq!((win.form.order, win.form.complement), (Order::Little, Complement::Twos));
    h.get_by_label("New block from the calculator");
    h.get_by_label("Add block over 10–18").click();
    h.run();
    h.run();
    let win = &h.state().1;
    assert_eq!(win.file.blocks.len(), 1, "{:?}", win.problem);
    assert_eq!(win.file.blocks[0].ranges, vec![(0x10..0x19).into()]);
    assert!(!win.has_pending_changes());
    h.get_by_label("New block over the selection");
    h.get_by_label("Verify").click();
    h.run();
    assert_eq!(h.state().1.status_text(&h.state().0), "checksums OK");
    assert!(!h.state().0.changes.can_undo(), "no byte was written");
}

#[test]
fn every_match_the_form_can_hold_makes_a_block_that_verifies() {
    // Eight bytes, so that every word size fits. Each method and form, stored in both orders.
    for (preset, (name, algorithm)) in presets().into_iter().enumerate() {
        let method = checksum::calculator::Method { algorithm: algorithm.clone(), with_complement: preset == MULTIPOINT_INDEX };
        let mut bytes = vec![0xEEu8; 0x40];
        bytes[0x10..0x18].copy_from_slice(b"12345678");
        let calculate = |bytes: &[u8]| {
            let range = 0x10..0x18;
            checksum::calculator::calculate(bytes, &[range], std::slice::from_ref(&method), 50).unwrap().remove(0).unwrap()
        };
        let o = calculate(&bytes);
        let forms: &[Complement] = if matches!(algorithm, Algorithm::Sum(_)) && preset != MULTIPOINT_INDEX {
            &[Complement::None, Complement::Ones, Complement::Twos]
        } else {
            &[Complement::None]
        };
        for &complement in forms {
            for order in [Order::Big, Order::Little] {
                let stored = match complement {
                    Complement::None => o.value,
                    Complement::Ones => !o.value,
                    Complement::Twos => o.value.wrapping_neg(),
                };
                let mut image = bytes.clone();
                let mut value = order.write(stored, o.width);
                if preset == MULTIPOINT_INDEX {
                    value.extend(order.write(!stored, o.width));
                }
                image[0x28..0x28 + value.len()].copy_from_slice(&value);
                let place = *calculate(&image).places.iter().find(|p| p.offset == 0x28).unwrap();
                let grid = HexGrid::new(Image::new(image));
                let svc = Svc::default();
                let mut win = ChecksumWindow { form: calculator::form_for("10-17", preset, &place), ..Default::default() };
                win.add_block(&grid, Providers::new(&svc.registry, &svc.names), None);
                let reports = checksum::verify(&win.file.blocks, grid.image.data(), Original::default(), &Registry::empty());
                assert_eq!(reports.len(), 1, "{name}: {:?}", win.problem);
                assert_eq!(reports[0].status, Status::Verified, "{name} {complement:?} {order:?}");
            }
        }
    }
}

#[test]
fn the_calculator_takes_typed_ranges_and_says_when_its_results_are_old() {
    let mut h = calculator(&[(0x19, &[0xDD])]);
    h.get_by_label("Use 8-bit sum of bytes at 19");
    // An edit retires the results until they are worked out again.
    h.state_mut().0.image.set_byte(0x18, 0);
    h.run();
    h.get_by_label("The file changed after this calculation. Calculate again.");
    assert!(h.get_by_label("Use 8-bit sum of bytes at 19").accesskit_node().is_disabled());
    h.state_mut().1.calculator.type_ranges("10-17");
    h.get_by_label("Calculate").click();
    h.run_steps(2);
    calculated(&mut h);
    h.get_by_label("10-17");
    // "12345678" is 0x1A4, and as 16-bit words D0D4.
    h.get_by_label("01A4");
    h.get_by_label("D0D4");
    h.state_mut().1.calculator.type_ranges("17-10");
    h.get_by_label("Calculate").click();
    h.run_steps(2);
    h.get_by_label("The range is reversed or outside the memory.");
}

#[test]
fn a_match_does_not_replace_a_draft_and_an_inverted_crc_cannot_be_used() {
    let ones = (!0x29B1u16).to_be_bytes();
    let mut h = calculator(&[(0x20, &ones), (0x30, &[0x01, 0xDD]), (0x38, &[0x01, 0xDD])]);
    let button = |h: &Harness<'static, State>, label: &str| h.get_by_label(label).accesskit_node().is_disabled();
    assert!(button(&h, "Use CRC-16/IBM-3740 (CCITT-FALSE) at 20"));
    assert!(!button(&h, "Use 16-bit sum of bytes at 30"));
    h.state_mut().1.form.name = "Mine".into();
    h.run();
    assert!(button(&h, "Use 16-bit sum of bytes at 30"));
    h.state_mut().1.form.name.clear();
    h.run();
    h.get_by_label("Use 16-bit sum of bytes at 30").click();
    h.run();
    // Opening it again keeps the results, and another match may replace an untouched one.
    h.get_by_label("Calculator…").click();
    h.run();
    h.get_by_label("Use 16-bit sum of bytes at 38").click();
    h.run();
    assert_eq!(h.state().1.form.storage, "38");
}

#[test]
fn a_block_saved_in_another_window_leaves_the_calculator_its_results() {
    let dir = crate::services::extensions::tests::TempDir::new("checksum-calculator-peer");
    let root = dir.0.join("Test.ltproj");
    let mut h = project_settings(&root, false);
    h.get_by_label("Calculator…").click();
    h.run_steps(2);
    for _ in 0..600 {
        h.step();
        if !h.state().1.calculator.busy() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.state().1.calculator.has_results());
    let (grid, win, _, project) = h.state_mut();
    win.refresh_from_peer(project, grid.element_index);
    assert!(win.calculator.has_results() && win.calculator.is_open(), "the bytes it read are the same");
    // Another memory is another matter.
    win.refresh_from_peer(project, 5);
    assert!(!win.calculator.has_results() && win.calculator.is_open());
    // Closing Checksums closes its calculator, which must not come back unasked.
    win.open = false;
    h.run();
    assert!(!h.state().1.calculator.is_open());
    h.state_mut().1.open = true;
    h.run();
    assert!(h.query_by_label("Checksum calculator").is_none());
}

#[test]
fn asking_for_the_calculator_again_does_not_restart_a_calculation_on_its_way() {
    let mut h = harness();
    let (grid, win, _) = h.state_mut();
    grid.select_ranges(vec![0x10..0x19]);
    let ctx = egui::Context::default();
    win.calculator.start(&ctx, grid, None);
    assert!(win.calculator.busy());
    // No frame has taken the answer yet. A restart would put the selection back in the box.
    win.calculator.type_ranges("0-3");
    win.calculator.start(&ctx, grid, None);
    assert!(win.calculator.busy());
    assert_eq!(win.calculator.typed(), "0-3");
}

#[test]
fn a_result_inside_the_range_or_too_common_is_marked() {
    let mut h = harness();
    h.state_mut().0.select_ranges(vec![0..8]);
    h.run();
    h.get_by_label("Calculator…").click();
    h.run_steps(2);
    calculated(&mut h);
    assert!(h.query_all_by_label("too common to search").count() >= 8, "sums of zeros");
    let (grid, _, _) = h.state_mut();
    grid.image.set_byte(2, 0x12);
    h.state_mut().1.calculator.type_ranges("0-7");
    h.get_by_label("Calculate").click();
    h.run_steps(2);
    calculated(&mut h);
    // The 8-bit sum of the range is its only byte that is not zero.
    h.get_by_label("Use 8-bit sum of bytes at 2");
    assert!(h.query_all_by_label("inside the range").count() >= 1);
}

#[test]
fn coverage_is_worked_out_again_only_when_something_it_depends_on_changes() {
    let mut svc = with_routine("sum", FakeChecksum::new("sum", 2));
    let block = |name: &str, algorithm: Algorithm, range: std::ops::Range<usize>, offset| {
        Block::new(name, algorithm, vec![range], Storage { offset, order: Order::Big, with_complement: false })
    };
    let mut grid = HexGrid::new(Image::new(vec![0; 0x40]));
    let mut win = ChecksumWindow::default();
    win.file.blocks.push(block("First", presets()[0].1.clone(), 0..8, 8));
    win.file.blocks.push(block("Routine", Algorithm::Routine { id: "sum".into(), params: serde_json::Value::Null }, 0x10..0x18, 0x18));
    // Several frames after each change: how often the coverage was worked out so far.
    let frames = |grid: &mut HexGrid, win: &mut ChecksumWindow, svc: &Svc| {
        for _ in 0..5 {
            win.refresh(grid, None, Providers::new(&svc.registry, &svc.names));
        }
        grid.coverage_builds
    };
    assert_eq!(frames(&mut grid, &mut win, &svc), 0, "off by default");
    grid.shading.checksum_coverage = true;
    assert_eq!(frames(&mut grid, &mut win, &svc), 1);
    assert_eq!(grid.coverage.covered, [0..8, 0x10..0x18]);
    assert_eq!(grid.coverage.storage.last(), Some(&(0x18..0x1A)));
    // The bytes themselves do not matter.
    grid.image.write(0, &[1, 2, 3]);
    assert_eq!(frames(&mut grid, &mut win, &svc), 1);

    win.file.blocks[0].ranges = vec![(0..4).into()];
    assert_eq!(frames(&mut grid, &mut win, &svc), 2, "a block changed");
    assert_eq!(grid.coverage.covered[0], 0..4);
    // A signed-out provider no longer says how much its routine stores.
    svc.registry.set_state("sum", ProviderState::NeedsSignIn { message: "Signed out".into() });
    assert_eq!(frames(&mut grid, &mut win, &svc), 3, "a provider changed");
    assert!(!grid.coverage.storage_at(0x18..0x19).is_some());
    svc.registry.set_state("sum", ProviderState::Ready);
    assert_eq!(frames(&mut grid, &mut win, &svc), 4);
    assert!(grid.coverage.storage_at(0x18..0x19).is_some());

    grid.shading.checksum_coverage = false;
    assert_eq!(frames(&mut grid, &mut win, &svc), 4);
    assert!(grid.coverage.is_empty(), "nothing is drawn while it is off");
    grid.shading.checksum_coverage = true;
    assert_eq!(frames(&mut grid, &mut win, &svc), 5);
    assert_eq!(grid.coverage.covered[0], 0..4);

    // Another file, shorter than the routine's range.
    let mut grid = HexGrid::new(Image::new(vec![0; 0x14]));
    grid.shading.checksum_coverage = true;
    assert_eq!(frames(&mut grid, &mut win, &svc), 1);
    assert_eq!(grid.coverage.covered, [0..4, 0x10..0x14]);
    grid.image = Image::new(vec![0; 0x12]);
    assert_eq!(frames(&mut grid, &mut win, &svc), 2, "the length changed");
    assert_eq!(grid.coverage.covered, [0..4, 0x10..0x12]);
}

#[test]
fn the_window_shows_coverage_in_the_hex_view_without_changing_anything() {
    let dir = std::env::temp_dir().join(format!("lt-checksum-coverage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = project_settings(&dir.join("Shown.ltproj"), false);
    assert!(h.state().0.coverage.is_empty(), "off by default");
    let bytes = h.state().0.image.data().to_vec();
    let file = h.state().1.file.clone();
    h.get_by_label("Show checksum coverage").click();
    h.run();
    let (grid, win, ..) = h.state();
    assert!(grid.shading.checksum_coverage);
    assert_eq!(grid.coverage.covered, std::slice::from_ref(&(0..8)));
    assert_eq!(grid.coverage.storage.first().map(|r| r.start), Some(8));
    assert!(grid.image.data() == bytes && grid.changes.is_empty() && win.file == file);
    h.get_by_label("Show checksum coverage").click();
    h.run();
    assert!(h.state().0.coverage.is_empty());
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

fn summed(name: &str, range: std::ops::Range<usize>, offset: u64) -> Block {
    Block::new(name, presets()[0].1.clone(), vec![range], Storage { offset, order: Order::Big, with_complement: false })
}

fn routine_block(range: std::ops::Range<usize>, offset: u64) -> Block {
    let algorithm = Algorithm::Routine { id: "sum".into(), params: serde_json::Value::Null };
    Block::new("Routine", algorithm, vec![range], Storage { offset, order: Order::Big, with_complement: false })
}

/// The guard of the next frame, and the map a fresh build gives for the same inputs.
fn guarded(grid: &mut HexGrid, win: &mut ChecksumWindow, svc: &Svc) -> Option<(Vec<usize>, bool)> {
    let providers = Providers::new(&svc.registry, &svc.names);
    win.refresh(grid, None, providers);
    let blocks = win.blocks();
    let registry = svc.registry.checksum_registry_for(routine_ids(&blocks));
    let len = grid.image.len();
    let fresh = le_core::preflight::Coverage::new(&blocks, len, &registry)
        .map(|c| ((0..len).filter(|&at| c.first_uncovered(at..at + 1).is_some()).collect(), c.uncertain()));
    let kept = grid.checksum_guard.as_ref().map(|guard| guard.map(len));
    assert_eq!(kept, win.warn_uncovered.then_some(fresh).flatten());
    kept
}

#[test]
fn the_cover_map_is_built_once_while_nothing_changes() {
    let svc = with_routine("sum", FakeChecksum::new("sum", 2));
    let mut grid = HexGrid::new(Image::new(vec![0; 0x40]));
    let mut win = ChecksumWindow { warn_uncovered: true, ..Default::default() };
    win.file.blocks.push(summed("First", 0..8, 8));
    win.file.blocks.push(routine_block(0x10..0x18, 0x18));
    for _ in 0..5 {
        guarded(&mut grid, &mut win, &svc);
    }
    assert_eq!(win.cover_builds, 1);
}

#[test]
fn the_edit_guard_follows_every_change_on_the_next_frame() {
    let mut svc = with_routine("sum", FakeChecksum::new("sum", 2));
    let mut grid = HexGrid::new(Image::new(vec![0; 0x40]));
    let mut win = ChecksumWindow { warn_uncovered: true, ..Default::default() };
    assert_eq!(guarded(&mut grid, &mut win, &svc), None, "no blocks");
    win.file.blocks.push(summed("First", 0..8, 8));
    let one = guarded(&mut grid, &mut win, &svc).unwrap();
    assert_eq!((one.0[0], one.1), (9, false));
    win.file.blocks.push(routine_block(0x10..0x18, 0x18));
    let added = guarded(&mut grid, &mut win, &svc).unwrap();
    assert!(!added.0.contains(&0x10) && !added.0.contains(&0x19) && !added.1, "a block added");
    win.file.blocks[0].ranges = vec![(0..4).into()];
    assert!(guarded(&mut grid, &mut win, &svc).unwrap().0.contains(&4), "a range edited");
    win.file.blocks[0].storage.offset = 0x30;
    let moved = guarded(&mut grid, &mut win, &svc).unwrap();
    assert!(moved.0.contains(&8) && !moved.0.contains(&0x30), "the storage moved");

    // The provider signs out, comes back, then is replaced by one that stores more.
    svc.registry.set_state("sum", ProviderState::NeedsSignIn { message: "Signed out".into() });
    let out = guarded(&mut grid, &mut win, &svc).unwrap();
    assert!(out.0.contains(&0x18) && out.1);
    svc.registry.set_state("sum", ProviderState::Ready);
    assert!(!guarded(&mut grid, &mut win, &svc).unwrap().1);
    svc = with_routine("sum", FakeChecksum::new("sum", 4));
    assert!(!guarded(&mut grid, &mut win, &svc).unwrap().0.contains(&0x1b), "a wider routine");

    grid.image = Image::new(vec![0; 0x19]);
    assert!(guarded(&mut grid, &mut win, &svc).unwrap().1, "the storage no longer fits");
    grid.image = Image::new(vec![0; 0x40]);

    let mut other = summed("Other", 0x20..0x28, 0x28);
    other.element_id = "second".into();
    win.file.blocks.push(other);
    let first = guarded(&mut grid, &mut win, &svc).unwrap();
    assert!(first.0.contains(&0x20));
    win.element = "second".into();
    assert!(!guarded(&mut grid, &mut win, &svc).unwrap().0.contains(&0x20), "the other element");
    win.element.clear();
    assert_eq!(guarded(&mut grid, &mut win, &svc).unwrap(), first);

    win.warn_uncovered = false;
    assert_eq!(guarded(&mut grid, &mut win, &svc), None);
    win.file.blocks[0].ranges = vec![(0..2).into()];
    win.warn_uncovered = true;
    assert!(guarded(&mut grid, &mut win, &svc).unwrap().0.contains(&2), "changed while the setting was off");

    win.file.blocks.retain(|b| b.name != "Routine");
    assert!(guarded(&mut grid, &mut win, &svc).unwrap().0.contains(&0x10), "a block removed");
    win.file.blocks.clear();
    assert_eq!(guarded(&mut grid, &mut win, &svc), None);
}

#[test]
fn the_advisory_uses_the_kept_cover_map() {
    let svc = with_routine("sum", FakeChecksum::new("sum", 2));
    let providers = Providers::new(&svc.registry, &svc.names);
    let mut grid = HexGrid::new(Image::new(vec![0; 0x40]));
    let mut win = ChecksumWindow { warn_uncovered: true, ..Default::default() };
    win.file.blocks.push(routine_block(0x10..0x18, 0x18));
    for _ in 0..5 {
        win.refresh(&mut grid, None, providers);
        assert!(win.pre_edit_warning(&grid, providers).unwrap().contains("0x0"));
    }
    assert_eq!(win.cover_builds, 1);
}

#[test]
fn the_advisory_follows_every_change_on_the_next_frame() {
    let mut svc = with_routine("sum", FakeChecksum::new("sum", 2));
    let mut grid = HexGrid::new(Image::new(vec![0; 0x40]));
    let mut win = ChecksumWindow { warn_uncovered: true, ..Default::default() };
    // The whole file is selected, so the advisory names the first byte no block reaches.
    grid.select_ranges(std::iter::once(0..0x40).collect());
    let shown = |grid: &HexGrid, win: &mut ChecksumWindow, svc: &Svc| {
        let text = win.pre_edit_warning(grid, Providers::new(&svc.registry, &svc.names))?;
        Some(text.strip_prefix("Selection outside checksum coverage at ").unwrap().to_string())
    };
    let gap = |at: &str| Some(at.to_string());
    assert_eq!(shown(&grid, &mut win, &svc), None, "no blocks");
    win.file.blocks.push(summed("First", 0..8, 8));
    assert_eq!(shown(&grid, &mut win, &svc), gap("0x9"), "a block added");
    win.file.blocks[0].ranges = vec![(0..4).into()];
    assert_eq!(shown(&grid, &mut win, &svc), gap("0x4"), "a range edited");
    win.file.blocks[0] = routine_block(0..8, 8);
    assert_eq!(shown(&grid, &mut win, &svc), gap("0xA"), "the method edited");
    svc.registry.set_state("sum", ProviderState::NeedsSignIn { message: "Signed out".into() });
    assert_eq!(shown(&grid, &mut win, &svc), gap("0x8 \u{b7} incomplete block information"), "signed out");
    svc.registry.set_state("sum", ProviderState::Ready);
    assert_eq!(shown(&grid, &mut win, &svc), gap("0xA"));
    svc = with_routine("sum", FakeChecksum::new("sum", 4));
    assert_eq!(shown(&grid, &mut win, &svc), gap("0xC"), "a wider routine");
    grid.image = Image::new(vec![0; 0xA]);
    assert_eq!(shown(&grid, &mut win, &svc), gap("0x8 \u{b7} incomplete block information"), "the length changed");
    grid.image = Image::new(vec![0; 0x40]);

    win.file.blocks[0].element_id = "second".into();
    assert_eq!(shown(&grid, &mut win, &svc), None, "no block in this element");
    win.element = "second".into();
    assert_eq!(shown(&grid, &mut win, &svc), gap("0xC"), "the other element");

    win.warn_uncovered = false;
    assert_eq!(shown(&grid, &mut win, &svc), None);
    win.file.blocks[0].ranges = vec![(0..2).into()];
    win.warn_uncovered = true;
    assert_eq!(shown(&grid, &mut win, &svc), gap("0x2"), "changed while the setting was off");
    win.file.blocks.clear();
    assert_eq!(shown(&grid, &mut win, &svc), None, "a block removed");
}

#[test]
fn unchanged_coverage_asks_for_no_registry() {
    let svc = with_routine("sum", FakeChecksum::new("sum", 2));
    let mut grid = HexGrid::new(Image::new(vec![0; 0x40]));
    let mut win = ChecksumWindow::default();
    win.file.blocks.push(routine_block(0x10..0x18, 0x18));
    grid.shading.checksum_coverage = true;
    for _ in 0..5 {
        win.refresh(&mut grid, None, Providers::new(&svc.registry, &svc.names));
    }
    assert_eq!((grid.coverage_builds, win.coverage_registries), (1, 1));
}

#[test]
fn the_shown_coverage_follows_every_change_on_the_next_frame() {
    let mut svc = with_routine("sum", FakeChecksum::new("sum", 2));
    let mut grid = HexGrid::new(Image::new(vec![0; 0x40]));
    let mut win = ChecksumWindow::default();
    grid.shading.checksum_coverage = true;
    let shown = |grid: &mut HexGrid, win: &mut ChecksumWindow, svc: &Svc| {
        win.refresh(grid, None, Providers::new(&svc.registry, &svc.names));
        (grid.coverage.covered.clone(), grid.coverage.storage.clone())
    };
    let one = |r: std::ops::Range<usize>| std::iter::once(r).collect::<Vec<_>>();
    let mut other = summed("Other", 0x20..0x28, 0x28);
    other.element_id = "second".into();
    win.file.blocks.push(other);
    assert_eq!(shown(&mut grid, &mut win, &svc), (vec![], vec![]), "no block in this element");
    win.file.blocks.push(routine_block(0x10..0x18, 0x18));
    assert_eq!(shown(&mut grid, &mut win, &svc), (one(0x10..0x18), one(0x18..0x1A)), "a block added");
    svc = with_routine("sum", FakeChecksum::new("sum", 4));
    assert_eq!(shown(&mut grid, &mut win, &svc).1, one(0x18..0x1C), "a wider routine");
    win.element = "second".into();
    assert_eq!(shown(&mut grid, &mut win, &svc), (one(0x20..0x28), one(0x28..0x29)), "the other element");
    win.element.clear();
    win.file.blocks.pop();
    assert_eq!(shown(&mut grid, &mut win, &svc), (vec![], vec![]), "a block removed");
}

/// Two table entries at 0x10 for `0..0x10` and `0x30..0x40`, with addresses counted from 80000h.
fn table_file() -> Vec<u8> {
    let mut bytes: Vec<u8> = (0..0x40).collect();
    for (at, start, end) in [(0x10usize, 0x80000u32, 0x8000Fu32), (0x20, 0x80030, 0x8003F)] {
        bytes[at..at + 4].copy_from_slice(&start.to_le_bytes());
        bytes[at + 4..at + 8].copy_from_slice(&end.to_le_bytes());
    }
    bytes
}

fn fields(table: &str, count: &str, base: &str) -> table::Fields {
    table::Fields { table: table.into(), count: count.into(), base: base.into() }
}

#[test]
fn the_table_form_takes_addresses_as_the_other_fields_do_and_says_what_is_wrong() {
    let bytes = table_file();
    let good = table::read(&fields("10", "2", "80000"), &bytes).unwrap();
    assert_eq!(good.len(), 2);
    assert_eq!(table::read(&fields(" 0x10 ", " 2 ", "$80000"), &bytes).unwrap(), good);
    assert_eq!(table::read(&fields("10h", "2", "80000H"), &bytes).unwrap(), good);
    let refusal = |f: table::Fields| table::read(&f, &bytes).unwrap_err();
    for table in ["", "1x", "-10"] {
        assert_eq!(refusal(fields(table, "2", "0")), "The table address is a hex number.");
    }
    assert_eq!(refusal(fields("10", "2", "")), "The base address is a hex number.");
    assert_eq!(refusal(fields("10", "2", "100000000")), "The base address is at most FFFFFFFF.");
    for count in ["", "0", "-1", "2h"] {
        assert_eq!(refusal(fields("10", count, "0")), "The number of entries is a whole number from 1.");
    }
}

#[test]
fn every_entry_is_listed_with_the_readers_own_words_for_a_refused_one() {
    let bytes = table_file();
    let found = table::read(&fields("10", "2", "80000"), &bytes).unwrap();
    let ranges: Vec<_> = found.iter().map(|e| e.as_ref().unwrap().ranges[0].range()).collect();
    assert_eq!(ranges, [0..0x10, 0x30..0x40]);
    // A base one entry too high refuses only that entry.
    let found = table::read(&fields("10", "2", "80001"), &bytes).unwrap();
    assert_eq!(found[0].as_ref().unwrap_err(), "entry 0: address 80000h is below the base 80001h");
    assert!(found[1].is_ok());
    // A count larger than the file stops at the first entry past it.
    for count in ["1000", &usize::MAX.to_string()] {
        let found = table::read(&fields("10", count, "80000"), &bytes).unwrap();
        assert_eq!(found.len(), 4);
        assert_eq!(found[3].as_ref().unwrap_err(), "entry 3 runs past the end of the file");
    }
    let found = table::read(&fields("FFFFFF", "5", "0"), &bytes).unwrap();
    assert_eq!(found, [Err("entry 0 runs past the end of the file".to_string())]);
    // A big file does not make the list as long as the file.
    let big = vec![0; 16 * 2000];
    assert_eq!(table::read(&fields("0", "1024", "0"), &big).unwrap().len(), 1024);
    assert_eq!(table::read(&fields("0", "1025", "0"), &big).unwrap_err(), "At most 1024 entries are read at once.");
}

fn type_into(h: &mut Harness<'static, State>, label: &str, text: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
    h.get_by_label(label).type_text(text);
    h.run_steps(3);
}

#[test]
fn blocks_from_a_table_are_previewed_added_unchecked_and_undone_in_one_step() {
    let mut h = harness();
    h.state_mut().0 = HexGrid::new(Image::new(table_file()));
    h.state_mut().0.shading.checksum_coverage = true;
    h.run_steps(3);
    h.get_by_label("Blocks from a table…").click();
    h.run_steps(3);
    type_into(&mut h, "Table starts at (hex, in the file)", "10");
    type_into(&mut h, "Number of entries", "3");
    type_into(&mut h, "Base address (hex)", "80000");
    h.get_by_label("multipoint 1 · 0–F · 16 bytes");
    h.get_by_label("multipoint 2 · 30–3F · 16 bytes");
    h.get_by_label("refused · entry 2: 33323130h–37363534h is not inside the file");
    assert!(h.state().1.file.blocks.is_empty(), "a preview adds nothing");
    let bytes = h.state().0.image.data().to_vec();
    h.get_by_label("Add 2 blocks").click();
    h.run_steps(4);
    let (grid, win, _) = h.state();
    assert!(!win.table.is_open());
    let blocks = &win.file.blocks;
    assert_eq!(
        blocks.iter().map(|b| (b.name.as_str(), b.storage.offset)).collect::<Vec<_>>(),
        [("multipoint 1", 0x18), ("multipoint 2", 0x28)]
    );
    assert!(blocks.iter().all(|b| b.algorithm == Algorithm::MULTIPOINT && b.storage.with_complement && !b.needs_original));
    assert_ne!(blocks[0].id, blocks[1].id);
    assert_eq!(win.status_text(grid), "checksums unchecked");
    assert!(grid.image.data() == bytes && !grid.changes.can_undo(), "no byte was written");
    assert_eq!(grid.coverage.covered, [0..0x10, 0x30..0x40], "shown at once");

    h.get_by_label("Undo adding 2 blocks").click();
    h.run_steps(4);
    let (grid, win, _) = h.state();
    assert!(win.file.blocks.is_empty());
    assert!(grid.coverage.covered.is_empty());
    assert!(h.query_by_label("Undo adding 2 blocks").is_none());
}

#[test]
fn undoing_leaves_other_blocks_and_is_not_offered_after_a_change_to_an_added_one() {
    let mut win = ChecksumWindow::default();
    let grid = HexGrid::new(Image::new(table_file()));
    win.file.blocks.push(summed("Mine", 0..8, 8));
    let found = table::read(&fields("10", "2", "80000"), grid.image.data()).unwrap();
    assert!(win.add_table_blocks(&found, None));
    assert!(win.add_table_blocks(&found[..1], None), "added again, with an id of its own");
    assert_ne!(win.file.blocks[1].id, win.file.blocks[3].id);
    assert_eq!(win.table.can_undo(&win.file), Some(1));
    assert_eq!(table::TableBlocks::undo_label(1), "Undo adding 1 block");
    win.undo_table_blocks(None);
    assert_eq!(win.file.blocks.len(), 3);
    assert_eq!(win.table.can_undo(&win.file), None, "one step only");

    assert!(win.add_table_blocks(&found, None));
    let edited = win.file.blocks.len() - 1;
    win.file.blocks[edited].name = "Renamed".into();
    assert_eq!(win.table.can_undo(&win.file), None);
    win.undo_table_blocks(None);
    assert_eq!(win.file.blocks.len(), 5, "nothing is taken out");
    assert!(!win.add_table_blocks(&[Err("refused".into())], None), "nothing readable, nothing added");
    win.load(None);
    assert_eq!(win.table.can_undo(&win.file), None);
}

#[test]
fn blocks_from_a_table_are_saved_to_the_project_only_when_it_can_be_written() {
    let dir = crate::services::extensions::tests::TempDir::new("checksum-table");
    let root = dir.0.join("Test.ltproj");
    let mut h = project_settings(&root, false);
    let original = project::checksums::load(&root).unwrap();
    let found = table::read(&fields("10", "2", "80000"), &table_file()).unwrap();
    let (_, win, _, project) = h.state_mut();
    assert!(win.add_table_blocks(&found, Some(project)));
    let saved = project::checksums::load(&root).unwrap();
    assert_eq!(saved.blocks.len(), 3);
    assert!(saved.blocks[1..].iter().all(|b| b.element_id == win.element));
    win.undo_table_blocks(Some(project));
    assert_eq!(project::checksums::load(&root).unwrap(), original);

    *project = Project::open_read_only(&root).unwrap();
    assert!(!win.add_table_blocks(&found, Some(project)));
    assert_eq!(win.file, original);
    assert_eq!(project::checksums::load(&root).unwrap(), original);
    h.run();
    assert!(h.get_by_label("Blocks from a table…").accesskit_node().is_disabled());
}
