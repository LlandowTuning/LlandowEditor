use super::*;
use crate::app::background::Background;
use crate::checksum_ui::ExportChecks;
use crate::services::extensions::tests::TempDir;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use le_core::checksum::{Algorithm, Block, ChecksumsFile, Complement, Order, Storage, SumSpec};
use le_core::preflight::{CoverageChanges, Review};
use le_core::project::Project;

type Ask = Harness<'static, (ExportAsk, Option<ExportAction>)>;
type Report = Harness<'static, (Review, Option<usize>)>;

fn dialog_for(ask: ExportAsk) -> Ask {
    let mut h = crate::test_harness().with_size([800.0, 900.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (ask, answer): &mut (ExportAsk, Option<ExportAction>)| {
            if let Some(a) = ask.show(ui.ctx(), 4096) {
                *answer = Some(a);
            }
        },
        (ask, None),
    );
    h.run_steps(3);
    h
}

fn dialog(format: FileFormat) -> Ask {
    dialog_for(ExportAsk::new("out.hex".into(), format))
}

fn report(width: f32, review: Review) -> Report {
    let mut h = crate::test_harness().with_size([width, 800.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (review, inspect): &mut (Review, Option<usize>)| show_review(ui, "Pre-export checks", review, inspect),
        (review, None),
    );
    h.run();
    h
}

fn group(count: usize, examples: &[(Option<usize>, &str)]) -> Group {
    Group { count, examples: examples.iter().map(|&(at, text)| (at, text.to_string())).collect() }
}

fn click(h: &mut Ask, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

#[test]
fn file_sizes_are_shown_in_the_unit_that_fits() {
    assert_eq!(bytes(0), "0 bytes");
    assert_eq!(bytes(1023), "1023 bytes");
    assert_eq!(bytes(1024), "1.0 KiB");
    assert_eq!(bytes(1536), "1.5 KiB");
    assert_eq!(bytes((1 << 20) - 1), "1024.0 KiB");
    assert_eq!(bytes(1 << 20), "1.00 MiB");
    assert_eq!(bytes(5 << 19), "2.50 MiB");
}

#[test]
fn large_counts_are_grouped_in_thousands() {
    for (n, text) in [(0, "0"), (999, "999"), (1000, "1,000"), (65536, "65,536"), (1_234_567, "1,234,567")] {
        assert_eq!(number(n), text);
    }
}

#[test]
fn an_identical_image_says_so_and_offers_nothing_to_inspect() {
    let h = report(700.0, Review::default());
    h.get_by_label("Identical to Original.");
    h.get_by_label("No findings");
    assert!(h.query_by_label_contains("changed byte").is_none());
}

#[test]
fn the_report_counts_in_the_singular_and_the_plural() {
    let one = Review { changed_bytes: 1, changed_maps: 1, unmapped_bytes: 1, ..Default::default() };
    let h = report(700.0, one);
    h.get_by_label_contains("1 changed byte  ·  1 changed map  ·  1 unmapped byte");
    h.get_by_label("No issues flagged in the enabled maps.");

    let many = Review { changed_bytes: 1200, changed_maps: 0, unmapped_bytes: 2, ..Default::default() };
    let h = report(340.0, many);
    // A narrow window keeps the counts as one wrapped sentence and drops the chip.
    h.get_by_label_contains("1200 changed bytes  ·  0 changed maps  ·  2 unmapped bytes");
    assert!(h.query_by_label("No findings").is_none());
}

#[test]
fn checksum_coverage_is_reported_and_marked_provisional_when_uncertain() {
    let coverage = CoverageChanges { covered: 2, uncovered: 1, storage: 4, uncertain: false };
    let review = Review { changed_bytes: 3, coverage: Some(coverage), ..Default::default() };
    let mut h = report(700.0, review);
    h.get_by_label("Checksum changes   2 covered  ·  1 uncovered  ·  4 storage bytes");
    assert!(h.query_by_label_contains("provisional").is_none());
    h.state_mut().0.coverage.as_mut().unwrap().uncertain = true;
    h.run();
    h.get_by_label_contains("Counts are provisional");
}

#[test]
fn a_finding_opens_to_its_reason_and_examples_and_an_offset_can_be_followed() {
    let mut review = Review { changed_bytes: 30, ..Default::default() };
    review.findings.insert(Finding::LargeChange, group(25, &[(Some(0x10), "Boost · row 1"), (None, "No address here")]));
    review.findings.insert(Finding::ReadOnly, group(1, &[(None, "Locked map")]));
    let mut h = report(700.0, review);
    h.get_by_label("26 findings");
    assert!(h.query_by_label("Boost · row 1").is_none(), "findings start closed");
    h.get_by_label("Large changes (25)").click();
    h.run();
    h.get_by_label_contains("At least 50% of a nonzero Original value");
    h.get_by_label("Boost · row 1");
    h.get_by_label("No address here");
    h.get_by_label("Showing the first 2 of 25.");
    assert_eq!(h.query_all_by_label_contains("0x000").count(), 1, "only the example with an offset has a link");
    h.get_by_label("0x00000010").click();
    h.run();
    assert_eq!(h.state().1, Some(0x10));

    // A group that shows every example, and needs no explanation, adds neither.
    h.get_by_label("Large changes (25)").click();
    h.run();
    h.get_by_label("Read-only maps changed (1)").click();
    h.run();
    h.get_by_label("Locked map");
    assert!(h.query_by_label_contains("Showing the first").is_none());
}

#[test]
fn escape_and_the_close_button_both_cancel_the_export() {
    let mut h = dialog(FileFormat::Binary);
    click(&mut h, "Close export");
    assert_eq!(h.state().1, Some(ExportAction::Cancel));
    let mut h = dialog(FileFormat::Binary);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().1, Some(ExportAction::Cancel));
}

#[test]
fn a_binary_export_needs_only_the_confirmation() {
    let mut h = dialog(FileFormat::Binary);
    click(&mut h, "Export");
    assert_eq!(h.state().1, None);
    click(&mut h, CHECKSUM_ACCEPT);
    click(&mut h, "Export");
    assert_eq!(h.state().1, Some(ExportAction::Write(0)));
}

#[test]
fn an_address_may_be_typed_with_a_hex_prefix_or_spaces() {
    for typed in ["8000", "0x8000", "0X8000", "$8000", "  8000  "] {
        let mut h = dialog(FileFormat::IntelHex);
        h.state_mut().0.accepted = true;
        h.state_mut().0.base = typed.into();
        h.run_steps(3);
        click(&mut h, "Export");
        assert_eq!(h.state().1, Some(ExportAction::Write(0x8000)), "{typed:?}");
    }
}

#[test]
fn an_empty_address_holds_the_export_without_calling_it_wrong() {
    let mut h = dialog(FileFormat::IntelHex);
    h.state_mut().0.accepted = true;
    h.run_steps(3);
    assert!(h.query_by_label_contains("entire image below 4 GiB").is_none());
    click(&mut h, "Export");
    assert_eq!(h.state().1, None);
}

#[test]
fn the_execution_start_is_stated_for_the_format_that_has_one() {
    let h = dialog(FileFormat::SRecord);
    h.get_by_label_contains("Execution start stays at 0x0 ");
    let h = dialog(FileFormat::IntelHex);
    h.get_by_label("No execution start record.");
}

#[test]
fn a_sparse_export_lists_its_ranges_and_can_fill_the_gaps() {
    let mut h = dialog(FileFormat::IntelHex);
    let ask = &mut h.state_mut().0;
    ask.base = "1000".into();
    ask.ranges = 5;
    ask.preview = vec![(0, 2), (16, 4), (256, 1)];
    h.run_steps(3);
    h.get_by_label("Write 5 ranges and omit gaps. 0x1000–0x1001, 0x1010–0x1013, 0x1100–0x1100, …");
    click(&mut h, "Include gaps and write every byte");
    h.get_by_label("Write 0x1000 through 0x1FFF.");
    assert!(h.state().0.include_gaps);
}

#[test]
fn the_notice_and_confirmation_match_what_was_checked() {
    let mut h = dialog(FileFormat::Binary);
    h.get_by_label("Not checked");
    h.get_by_label(CHECKSUM_ACCEPT);
    h.state_mut().0.checksums = Some("Local blocks: all correct.".into());
    h.run_steps(3);
    h.get_by_label("Report available");
    h.get_by_label("I understand the limits of these checks and take responsibility");
    assert!(h.query_by_label(CHECKSUM_ACCEPT).is_none());
    h.state_mut().0.cannot_check = vec!["Block A needs a plugin".into(), "Block B failed".into()];
    h.run_steps(3);
    h.get_by_label("Incomplete");
    h.get_by_label_contains("could not be checked");
    h.get_by_label("Block A needs a plugin");
    h.get_by_label("Block B failed");
}

#[test]
fn a_read_only_project_says_no_receipt_will_be_kept() {
    let dir = TempDir::new("export-read-only");
    let root = dir.0.join("p.ltproj");
    let writer = Project::create(&root, "p", vec![7; 4096]).unwrap();
    let grid = crate::grid::HexGrid::new(le_core::Image::new(vec![7; 4096]));
    let file = dir.0.join("out.bin");
    let h = dialog_for(ExportAsk::for_document(file.clone(), FileFormat::Binary, &grid, &writer));
    h.get_by_label("Export receipt saved with project");
    let reader = Project::open_read_only(&root).unwrap();
    let h = dialog_for(ExportAsk::for_document(file, FileFormat::Binary, &grid, &reader));
    h.get_by_label("Read-only project · no receipt");
}

#[test]
fn a_failed_preflight_says_why_and_does_not_block_a_confirmed_export() {
    let dir = TempDir::new("export-no-preflight");
    let project = Project::create(&dir.0.join("p.ltproj"), "p", vec![7; 4096]).unwrap();
    let grid = crate::grid::HexGrid::new(le_core::Image::new(vec![7; 4096]));
    let mut ask = ExportAsk::for_document(dir.0.join("out.bin"), FileFormat::Binary, &grid, &project);
    ask.source.as_mut().unwrap().review = Err("The settings cannot be read.".into());
    ask.accepted = true;
    let mut h = dialog_for(ask);
    h.get_by_label_contains("Pre-export checks unavailable. The settings cannot be read.");
    click(&mut h, "Export");
    assert_eq!(h.state().1, Some(ExportAction::Write(0)));
}

/// An export of a project with one local checksum block.
fn with_local_block(dir: &TempDir) -> Ask {
    let root = dir.0.join("p.ltproj");
    let project = Project::create(&root, "p", vec![0; 4096]).unwrap();
    let mut file = ChecksumsFile::new();
    file.blocks.push(Block::new(
        "sum",
        Algorithm::Sum(SumSpec::new(1, 8, Complement::None, Order::Big)),
        std::iter::once(0..4).collect(),
        Storage { offset: 4, order: Order::Big, with_complement: false },
    ));
    le_core::project::checksums::save(&root, &file).unwrap();
    let registry = Default::default();
    let checks = ExportChecks::capture(&project, crate::services::providers::Providers::new(&registry, &Default::default())).unwrap();
    let mut ask = ExportAsk::new(dir.0.join("out.bin"), FileFormat::Binary);
    ask.local = Some(checks);
    dialog_for(ask)
}

#[test]
fn local_blocks_offer_a_preview_of_the_corrections() {
    let dir = TempDir::new("export-local-offer");
    let mut h = with_local_block(&dir);
    h.get_by_label_contains("reopened and checked against the configured blocks");
    click(&mut h, "Preview local checksum corrections");
    assert_eq!(h.state().1, Some(ExportAction::PreviewLocal));
}

#[test]
fn nothing_can_be_exported_while_corrections_are_being_worked_out() {
    let dir = TempDir::new("export-local-busy");
    let mut h = with_local_block(&dir);
    let (job, _reply) = Background::waiting();
    h.state_mut().0.local_job = Some(job);
    h.state_mut().0.accepted = true;
    h.run_steps(3);
    h.get_by_label("Checking a corrected copy…");
    assert!(h.get_by_label("Export").accesskit_node().is_disabled());
    click(&mut h, "Export");
    assert_eq!(h.state().1, None);
}

#[test]
fn a_refused_correction_says_why_and_the_file_can_still_be_exported_as_it_is() {
    let dir = TempDir::new("export-local-refused");
    let mut h = with_local_block(&dir);
    h.state_mut().0.local_preview = Some(Err("Cannot correct the export. Block overlaps.".into()));
    h.state_mut().0.accepted = true;
    h.run_steps(3);
    h.get_by_label("Cannot correct the export. Block overlaps.");
    assert!(h.query_by_label("Preview local checksum corrections").is_none());
    click(&mut h, "Export");
    assert_eq!(h.state().1, Some(ExportAction::Write(0)));
}

#[test]
fn choosing_the_local_corrections_renames_the_export_button() {
    let dir = TempDir::new("export-local-use");
    let mut h = with_local_block(&dir);
    h.state_mut().0.local_preview = Some(Ok(vec![1; 4096]));
    h.state_mut().0.local_review = Some(Review { changed_bytes: 2, ..Default::default() });
    h.run_steps(3);
    h.get_by_label("With local checksum corrections");
    assert!(h.query_by_label("Export corrected copy").is_none(), "not until the user chooses it");
    click(&mut h, "Use local corrections in the export only");
    assert!(h.state().0.local_only);
    assert!(h.query_by_label("Export").is_none());
    h.get_by_label("The working image will stay unchanged.");
    click(&mut h, "I understand the limits of these checks and take responsibility");
    click(&mut h, "Export corrected copy");
    assert_eq!(h.state().1, Some(ExportAction::Write(0)));
}
