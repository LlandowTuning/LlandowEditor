use super::*;
use le_services::ChecksumChange;

#[test]
fn diagnostic_requests_follow_memory_and_reject_stale_replies() {
    let tmp = tempfile::tempdir().unwrap();
    let mut p = crate::maps_ui::two_elements(&tmp.path().join("dual.ltproj"), &[0; 64]);
    let flash = crate::app::session::project_grid(&p, 1.);
    p.write(1, 0, &[91]).unwrap();
    assert!(p.set_active_index(1));
    let eeprom = crate::app::session::project_grid(&p, 1.);
    let stamp = bound(&eeprom, &p);
    let (fake, services) = le_services::testing::FakeServices::new().shared();
    let mut w = DtcWindow::default();
    let ctx = egui::Context::default();
    w.scan(&ctx, &flash, &p, services.clone(), None);
    assert_eq!(w.problem.as_deref(), Some(CHANGED_WHILE));
    w.scan(&ctx, &eeprom, &p, services.clone(), None);
    let DtcStage::Scanning { rx, .. } = std::mem::take(&mut w.stage) else { panic!() };
    let _ = rx.wait(std::time::Duration::from_secs(5)).unwrap();
    let scan = DtcScan {
        found: DtcFound::Found,
        profile: Some("fixture".into()),
        candidates: vec![],
        can_disable: true,
        codes: vec![],
        message: None,
    };
    w.switch_off(&ctx, &eeprom, &p, services, stamp, scan, vec![]);
    let DtcStage::Switching { rx, .. } = &w.stage else { panic!() };
    let _ = rx.wait(std::time::Duration::from_secs(5)).unwrap();
    let hash = project::fsio::sha256_hex(eeprom.image.data());
    for kind in ["dtc_scan", "dtc_edit"] {
        assert_eq!(fake.count(kind), 1);
        assert_eq!(fake.count(&format!("{kind} second {hash}")), 1);
    }
    assert!(p.set_active_index(0));
    w.take_replies(&flash, Some(&p));
    assert!(matches!(w.stage, DtcStage::Ready));
    assert_eq!(w.problem.as_deref(), Some(CHANGED_WHILE));
}

#[test]
fn container_review_converts_without_a_permission_box_and_can_be_cancelled() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let (_, services) = le_services::testing::FakeServices::new().shared();
    let window = ContainerWindow {
        open: true,
        stage: ContainerStage::Chosen {
            path: "Workshop.ols".into(),
            name: "Workshop.ols".into(),
            kind: ContainerKind::Ols,
            bytes: vec![0; 4096],
        },
        ..Default::default()
    };
    let mut h = egui_kittest::Harness::builder().with_size([480., 520.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, w: &mut ContainerWindow| {
            assert!(w.show(ui.ctx(), Some(services.clone()), true).is_none());
        },
        window,
    );
    h.run();
    assert!(h.query_by_label("I have the right to use this file").is_none());
    assert!(!h.get_by_label("Convert").accesskit_node().is_disabled());
    #[cfg(feature = "render-tests")]
    if let Some(out) = std::env::var_os("LT_RENDER_DIR") {
        h.render().unwrap().save(PathBuf::from(out).join("container-review.png")).unwrap();
    }
    h.get_by_label("Cancel").click();
    h.run();
    assert!(matches!(h.state().stage, ContainerStage::Pick));
}

#[test]
fn preflight_online_consent_and_export_confirmation_are_independent() {
    use crate::project::formats_io::{ExportAction, ExportAsk};
    use egui_kittest::kittest::Queryable;
    let dir = crate::services::extensions::tests::TempDir::new("export-consent");
    let project = Project::create(&dir.0.join("p.ltproj"), "p", vec![1; 64]).unwrap();
    let original = project.original(0).unwrap();
    let (fake, services) = le_services::testing::FakeServices::new().shared();
    *fake.checksum_changes.lock().unwrap() = Some(vec![ChecksumChange { offset: 7, before: vec![1], after: vec![2] }]);
    let source = dir.0.join("read.bin");
    std::fs::write(&source, original).unwrap();
    crate::checksum_ui::declare_read_in_ui(&project, &source, true);
    let check = ExportCheck::new(services, &project, original);
    let mut ask = ExportAsk::new(dir.0.join("out.bin"), le_core::formats::FileFormat::Binary);
    ask.online = Some(check);
    ask.signed_in = true;
    let mut h =
        egui_kittest::Harness::builder().with_size([920., 960.]).with_max_steps(32).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (ask, answer): &mut (ExportAsk, Option<ExportAction>)| {
                ask.online.as_mut().unwrap().take_reply(&project);
                if let Some(action) = ask.show(ui.ctx(), 64) {
                    *answer = Some(action);
                }
            },
            (ask, None),
        );
    h.run();
    h.get_by_label("Checksum check").click();
    h.run();
    assert!(h.query_by_label_contains("under your account").is_none());
    assert_eq!(fake.count("checksum_changes"), 0);
    assert!(!h.state().0.accepted);
    h.get_by_label("Check checksums").click();
    for _ in 0..100 {
        // The spinner keeps requesting frames until the fake service replies.
        h.step();
        if h.state().0.online.as_ref().unwrap().has_result() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.run();
    assert_eq!(fake.count("checksum_changes"), 1);
    h.get_by_label("With the proposed corrections");
    h.get_by_label("Fix and export").click();
    h.run();
    assert!(h.state().1.is_none());
    h.get_by_label_contains("I understand the limits").click();
    h.run();
    h.get_by_label("Export as is").click();
    h.run();
    assert_eq!(h.state().1, Some(ExportAction::Write(0)));
    assert!(!h.state().0.fix);
    h.state_mut().1 = None;
    h.get_by_label("Fix and export").click();
    h.run();
    assert_eq!(h.state().1, Some(ExportAction::Write(0)));
    assert!(h.state().0.fix);
    assert_eq!(project.working(0).unwrap(), original);
}

#[test]
fn preflight_also_reviews_the_corrected_proposal_before_any_edit() {
    let dir = crate::services::extensions::tests::TempDir::new("correction-preflight");
    let project = Project::create(&dir.0.join("p.ltproj"), "p", vec![1; 64]).unwrap();
    let (fake, services) = le_services::testing::FakeServices::new().shared();
    *fake.checksum_changes.lock().unwrap() = Some(vec![ChecksumChange { offset: 7, before: vec![1], after: vec![2] }]);
    let original = project.original(0).unwrap();
    let mut check = ExportCheck::new(services, &project, original);
    let result = ChecksumPreview::check(&*fake, &check.context, &check.element, original, original, true);
    check.stage = CheckStage::Checking(crate::app::background::Background::finished(result));
    check.take_reply(&project);
    let CheckStage::Checked(_, Some(review)) = &check.stage else { panic!("no review") };
    assert_eq!((review.changed_bytes, review.unmapped_bytes), (1, 1));
    assert_eq!(review.findings[&le_core::preflight::Finding::Unmapped].examples[0].0, Some(7));
    assert_eq!(project.working(0).unwrap(), original);
    assert_eq!(check.fix(original, original).unwrap().patches[0].offset, 7);
}

fn off(changes: Vec<ChecksumChange>) -> DtcOff {
    DtcOff { requested: vec!["P0401".into()], affected: vec!["P0401".into(), "P0402".into()], changes }
}

#[test]
fn a_dtc_proposal_becomes_one_edit_of_exactly_its_bytes() {
    let image = vec![0u8, 1, 2, 3, 4, 5, 6, 7];
    let p = dtc_proposal(
        &off(vec![
            ChecksumChange { offset: 2, before: vec![2, 3], after: vec![0, 3] },
            ChecksumChange { offset: 6, before: vec![6], after: vec![9] },
        ]),
        &image,
    )
    .unwrap();
    assert_eq!(p.patches.len(), 2);
    assert_eq!(p.cells, 2);
    assert!(p.label.contains("P0402"));
}

#[test]
fn a_dtc_proposal_for_other_bytes_is_refused() {
    let image = vec![0u8; 8];
    assert!(dtc_proposal(&off(vec![ChecksumChange { offset: 2, before: vec![2], after: vec![0] }]), &image).is_err());
    assert!(dtc_proposal(&off(vec![ChecksumChange { offset: 7, before: vec![0, 0], after: vec![1, 1] }]), &image).is_err());
    assert!(dtc_proposal(&off(vec![ChecksumChange { offset: usize::MAX, before: vec![0], after: vec![1] }]), &image).is_err());
}

#[test]
fn the_disclosure_names_the_details_and_never_customers() {
    let mut details = BTreeMap::new();
    details.insert("ecu".to_string(), "EDC17C64".to_string());
    let s = describe_context(&UploadContext::original(details));
    assert!(s.contains("ecu = EDC17C64") && s.contains("original"), "{s}");
    let u = describe_context(&UploadContext::unknown());
    assert!(u.contains("unknown origin") && u.contains("no project details"), "{u}");
}

#[test]
fn saving_never_overwrites() {
    let dir = crate::services::extensions::tests::TempDir::new("online-save");
    let path = dir.0.join("a.bin");
    write_new(&path, b"one").unwrap();
    assert!(write_new(&path, b"two").unwrap_err().contains("already exists"));
    assert_eq!(std::fs::read(&path).unwrap(), b"one");
}

use crate::app::background::Background;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use le_services::online::DtcCode;

/// A 64-byte project of threes; `declare` gives its original stock evidence.
fn project(declare: bool) -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::create(&dir.path().join("p.ltproj"), "p", vec![3; 64]).unwrap();
    if declare {
        let read = dir.path().join("read.bin");
        std::fs::write(&read, project.original(0).unwrap()).unwrap();
        crate::checksum_ui::declare_read_in_ui(&project, &read, true);
    }
    (dir, project)
}

fn code(name: &str, on: bool, can_disable: bool) -> DtcCode {
    DtcCode { code: name.into(), on, can_disable, records: 1, related: vec![] }
}

fn found() -> DtcScan {
    DtcScan {
        found: DtcFound::Found,
        profile: Some("fixture".into()),
        candidates: vec![],
        can_disable: true,
        codes: vec![code("P0401", true, true), code("P0402", false, true), code("P0403", true, false)],
        message: None,
    }
}

#[test]
fn only_an_original_with_stock_evidence_is_named_as_original_or_modified() {
    let (_dir, p) = project(false);
    assert!(stock_original(&p).unwrap_err().contains("needs stock evidence"));
    let mut edited = p.original(0).unwrap().to_vec();
    edited[5] = 9;
    assert_eq!(upload_context(&p, &edited).role, FileRole::Unknown);

    let (_dir, p) = project(true);
    assert_eq!(stock_original(&p).unwrap(), p.original(0).unwrap());
    let original = upload_context(&p, p.original(0).unwrap());
    assert_eq!((original.role, original.original), (FileRole::Original, None));
    let modified = upload_context(&p, &edited);
    assert_eq!(modified.role, FileRole::Modified);
    let reference = modified.original.clone().unwrap();
    assert_eq!((reference.length, reference.changed_bytes), (64, 1));
    assert_eq!(reference.sha256, project::fsio::sha256_hex(p.original(0).unwrap()));
    assert_eq!(reference.version_label, p.versions().versions[0].name);
    assert!(describe_context(&modified).contains("(1 byte differs from the original)"));
}

#[test]
fn unreadable_checksum_settings_withhold_the_original() {
    let (_dir, p) = project(true);
    std::fs::write(p.root().join("checksums.json"), b"{").unwrap();
    assert!(stock_original(&p).unwrap_err().starts_with("Cannot read checksum settings."));
    assert_eq!(upload_context(&p, p.original(0).unwrap()).role, FileRole::Unknown);
}

#[test]
fn long_runs_and_counts_are_shown_shortened_and_in_the_singular() {
    assert_eq!(hex(&[0xAB, 1]), "AB 01");
    assert!(!hex(&[0; 32]).ends_with('…'));
    let long = hex(&[0; 33]);
    assert!(long.ends_with(" …") && long.matches("00").count() == 32, "{long}");
    assert_eq!(plural(1, "byte", "bytes"), "1 byte");
    assert_eq!(plural(0, "byte", "bytes"), "0 bytes");
}

/// A DTC window and the file it works on, drawn as the app draws it.
struct Dtc {
    window: DtcWindow,
    grid: HexGrid,
    project: Project,
    _dir: tempfile::TempDir,
}

impl Dtc {
    fn new() -> Self {
        let (dir, project) = project(false);
        let grid = crate::app::session::project_grid(&project, 1.);
        Self { window: DtcWindow { open: true, ..Default::default() }, grid, project, _dir: dir }
    }

    fn bound(&self) -> Bound {
        bound(&self.grid, &self.project)
    }

    fn reply(&mut self) {
        self.window.take_replies(&self.grid, Some(&self.project));
    }

    fn edit(&mut self, at: usize) {
        let edit = Proposal::bytes(&self.grid.image, at, &[9], "type").unwrap();
        self.grid.commit(edit);
    }
}

#[test]
fn a_dtc_answer_shows_the_codes_and_a_failure_says_why() {
    let mut d = Dtc::new();
    d.window.stage = DtcStage::Scanning { bound: d.bound(), rx: Background::finished(Ok(found())) };
    d.reply();
    assert!(matches!(&d.window.stage, DtcStage::Scanned { picked, .. } if picked.is_empty()));

    d.window.stage = DtcStage::Scanning { bound: d.bound(), rx: Background::finished(Err("No credit left.".into())) };
    d.reply();
    assert!(matches!(d.window.stage, DtcStage::Ready));
    assert_eq!(d.window.problem.as_deref(), Some("No credit left."));

    let (rx, reply) = Background::waiting();
    d.window.stage = DtcStage::Scanning { bound: d.bound(), rx };
    d.reply();
    assert!(matches!(d.window.stage, DtcStage::Scanning { .. }), "still waiting");
    drop(reply);
    d.reply();
    assert!(matches!(d.window.stage, DtcStage::Ready));
    assert_eq!(d.window.problem.as_deref(), Some("Finding the DTC tables stopped without an answer."));
}

#[test]
fn a_refused_switch_off_keeps_the_found_codes_and_says_nothing_changed() {
    let mut d = Dtc::new();
    d.window.stage = DtcStage::Switching { bound: d.bound(), scan: found(), rx: Background::finished(Err("Too many codes.".into())) };
    d.reply();
    assert!(matches!(&d.window.stage, DtcStage::Scanned { scan, .. } if scan.codes.len() == 3));
    assert_eq!(d.window.problem.as_deref(), Some("Too many codes. Nothing was changed."));

    let (rx, reply) = Background::waiting();
    drop(reply);
    d.window.stage = DtcStage::Switching { bound: d.bound(), scan: found(), rx };
    d.reply();
    assert!(matches!(d.window.stage, DtcStage::Scanned { .. }));
    assert!(d.window.problem.as_deref().unwrap().ends_with("Nothing was changed."));
}

#[test]
fn found_codes_and_proposals_are_dropped_once_the_file_is_edited() {
    for proposed in [false, true] {
        let mut d = Dtc::new();
        let (bound, scan) = (d.bound(), found());
        d.window.stage = if proposed {
            DtcStage::Proposed { bound, scan, off: off(vec![]) }
        } else {
            DtcStage::Scanned { bound, scan, picked: BTreeSet::new(), candidate: 0 }
        };
        d.reply();
        assert!(!matches!(d.window.stage, DtcStage::Ready), "nothing changed yet");
        d.edit(3);
        d.reply();
        assert!(matches!(d.window.stage, DtcStage::Ready));
        assert!(d.window.problem.as_deref().unwrap().contains("Find them again"));
    }
}

#[test]
fn a_dtc_request_that_cannot_be_made_says_why_and_sends_nothing() {
    let mut d = Dtc::new();
    let (fake, services) = le_services::testing::FakeServices::new().shared();
    let ctx = egui::Context::default();
    let empty = HexGrid::new(le_core::Image::new(vec![]));
    d.window.scan(&ctx, &empty, &d.project, services.clone(), None);
    assert!(d.window.problem.as_deref().unwrap().contains("up to 32 MiB"));
    let unnamed = DtcScan { profile: None, ..found() };
    let bound = d.bound();
    d.window.switch_off(&ctx, &d.grid, &d.project, services.clone(), bound, unnamed, vec!["P0401".into()]);
    assert!(d.window.problem.as_deref().unwrap().contains("no DTC layout"));
    let before = d.bound();
    d.edit(3);
    d.window.switch_off(&ctx, &d.grid, &d.project, services, before, found(), vec!["P0401".into()]);
    assert_eq!(d.window.problem.as_deref(), Some(CHANGED_WHILE));
    assert!(matches!(d.window.stage, DtcStage::Ready));
    assert!(fake.log.lock().unwrap().is_empty());
}

#[test]
fn a_dtc_proposal_applies_as_one_undo_step_only_to_the_file_it_was_made_for() {
    let change = |before: u8| off(vec![ChecksumChange { offset: 2, before: vec![before], after: vec![0] }]);
    let mut d = Dtc::new();
    d.window.stage = DtcStage::Proposed { bound: d.bound(), scan: found(), off: change(3) };
    d.window.apply(&mut d.grid, &d.project);
    assert_eq!(d.grid.image.data()[2], 0);
    assert_eq!(d.grid.note.as_deref(), Some("2 DTCs switched off; checksums were not corrected"));
    assert!(d.window.problem.is_none());
    d.grid.undo();
    assert_eq!(d.grid.image.data()[2], 3);

    let mut d = Dtc::new();
    d.window.stage = DtcStage::Proposed { bound: d.bound(), scan: found(), off: change(8) };
    d.window.apply(&mut d.grid, &d.project);
    assert!(d.window.problem.as_deref().unwrap().starts_with("Not applied:"));

    d.window.stage = DtcStage::Proposed { bound: d.bound(), scan: found(), off: change(3) };
    d.edit(9);
    d.window.apply(&mut d.grid, &d.project);
    assert_eq!(d.window.problem.as_deref(), Some(CHANGED_WHILE));
    assert_eq!(d.grid.image.data()[2], 3);
}

fn dtc_harness(d: Dtc, online: bool, services: Option<Services>) -> Harness<'static, Dtc> {
    let mut h = Harness::builder()
        .with_size([800., 800.])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(move |ui, d: &mut Dtc| d.window.show(ui.ctx(), &mut d.grid, Some(&d.project), services.clone(), online), d);
    h.run_steps(4);
    h
}

fn click<S>(h: &mut Harness<'_, S>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

fn disabled<S>(h: &Harness<'_, S>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

fn fake() -> Services {
    le_services::testing::FakeServices::new().shared().1
}

#[test]
fn the_dtc_window_says_what_is_missing_before_it_can_be_used() {
    let h = dtc_harness(Dtc::new(), true, None);
    h.get_by_label_contains("No online service is available");

    let mut h = Harness::new_ui_state(
        |ui, (w, grid): &mut (DtcWindow, HexGrid)| w.show(ui.ctx(), grid, None, None, true),
        (DtcWindow { open: true, ..Default::default() }, HexGrid::new(le_core::Image::new(vec![0; 16]))),
    );
    h.run_steps(4);
    h.get_by_label_contains("Open a project first.");

    let h = dtc_harness(Dtc::new(), false, Some(fake()));
    assert!(disabled(&h, "Find DTC tables"));
    h.get_by_label("Connect an account to use this.");
}

#[test]
fn only_codes_that_can_be_switched_off_can_be_picked() {
    let mut d = Dtc::new();
    d.window.stage = DtcStage::Scanned { bound: d.bound(), scan: found(), picked: BTreeSet::new(), candidate: 0 };
    let mut h = dtc_harness(d, true, Some(fake()));
    assert!(!disabled(&h, "P0401"));
    assert!(disabled(&h, "P0402"), "already off");
    assert!(disabled(&h, "P0403"), "the service cannot");
    assert!(disabled(&h, "Propose switching off 0 codes"));
    click(&mut h, "P0401");
    assert!(!disabled(&h, "Propose switching off 1 code"));
    click(&mut h, "P0401");
    assert!(disabled(&h, "Propose switching off 0 codes"));
    click(&mut h, "Start again");
    assert!(matches!(h.state().window.stage, DtcStage::Ready));
}

#[test]
fn a_file_with_several_layouts_or_none_says_so() {
    let mut d = Dtc::new();
    let scan = DtcScan { found: DtcFound::Unsupported, codes: vec![], ..found() };
    d.window.stage = DtcStage::Scanned { bound: d.bound(), scan, picked: BTreeSet::new(), candidate: 0 };
    let h = dtc_harness(d, true, Some(fake()));
    h.get_by_label("No DTC tables were found in this file.");
    assert!(h.query_by_label_contains("Propose").is_none());

    let mut d = Dtc::new();
    let scan = DtcScan { found: DtcFound::Ambiguous, candidates: vec!["First".into(), "Second".into()], ..found() };
    d.window.stage = DtcStage::Scanned { bound: d.bound(), scan, picked: BTreeSet::new(), candidate: 0 };
    let mut h = dtc_harness(d, true, Some(fake()));
    click(&mut h, "Second");
    assert!(matches!(h.state().window.stage, DtcStage::Scanned { candidate: 1, .. }));
    h.get_by_label("Use this layout");
}

#[test]
fn discarding_a_proposal_goes_back_to_the_codes_without_an_edit() {
    let mut d = Dtc::new();
    let change = off(vec![ChecksumChange { offset: 2, before: vec![3], after: vec![0] }]);
    d.window.stage = DtcStage::Proposed { bound: d.bound(), scan: found(), off: change.clone() };
    let mut h = dtc_harness(d, true, Some(fake()));
    h.get_by_label("Switched off, related codes included: P0401, P0402");
    click(&mut h, "Discard");
    assert!(matches!(h.state().window.stage, DtcStage::Scanned { .. }));
    assert!(!h.state().grid.changes.can_undo());

    let bound = h.state().bound();
    h.state_mut().window.stage = DtcStage::Proposed { bound, scan: found(), off: change };
    h.run_steps(4);
    click(&mut h, "Apply as one edit");
    assert_eq!(h.state().grid.image.data()[2], 0);

    let bound = h.state().bound();
    h.state_mut().window.stage = DtcStage::Proposed { bound, scan: found(), off: off(vec![]) };
    h.run_steps(4);
    h.get_by_label("Nothing to change: the codes are already off.");
    assert!(disabled(&h, "Apply as one edit"));
}

fn extracted(files: &[&str]) -> ExtractedContainer {
    ExtractedContainer {
        kind: ContainerKind::FrfSgo,
        files: files.iter().map(|n| ExtractedFile { name: (*n).into(), address: None, bank: None, bytes: vec![1] }).collect(),
        warnings: vec!["One block was skipped.".into()],
        best_effort: true,
        licence: None,
        source_url: None,
    }
}

fn sending(rx: Background<Result<ExtractedContainer, String>>) -> ContainerWindow {
    ContainerWindow { open: true, stage: ContainerStage::Sending { name: "car.frf".into(), rx }, ..Default::default() }
}

#[test]
fn a_conversion_with_nothing_to_offer_goes_back_to_choosing_with_the_reason() {
    let (lost, reply) = Background::waiting();
    drop(reply);
    for (rx, why) in [
        (Background::finished(Err("Unreadable container.".to_string())), "Unreadable container."),
        (Background::finished(Ok(extracted(&[]))), "car.frf: the service found no binaries in it."),
        (lost, "The conversion stopped without an answer."),
    ] {
        let mut w = sending(rx);
        w.take_reply();
        assert!(matches!(w.stage, ContainerStage::Pick));
        assert_eq!(w.problem.as_deref(), Some(why));
        w.revoke();
        assert!(w.problem.is_none());
    }
    let mut w = sending(Background::finished(Ok(extracted(&["a", "b"]))));
    w.take_reply();
    assert!(matches!(w.stage, ContainerStage::Done { picked: 0, .. }));
}

fn done(name: &str, online: bool) -> Harness<'static, ContainerWindow> {
    let window = ContainerWindow {
        open: true,
        stage: ContainerStage::Done { name: name.into(), result: extracted(&["boot", "cal"]), picked: 0 },
        ..Default::default()
    };
    let services = fake();
    let mut h = Harness::builder().with_size([800., 700.]).with_context_setup(crate::theme::apply).build_ui_state(
        move |ui, w: &mut ContainerWindow| {
            assert!(w.show(ui.ctx(), Some(services.clone()), online).is_none());
        },
        window,
    );
    h.run_steps(4);
    h
}

#[test]
fn a_converted_container_lists_its_binaries_and_warnings() {
    let mut h = done("car.frf", true);
    h.get_by_label("car.frf: 2 binaries, each checked against the service's digest.");
    h.get_by_label("One block was skipped.");
    h.get_by_label_contains("fallback that may be wrong");
    assert!(!disabled(&h, "Identify and create project…"));
    click(&mut h, "cal");
    assert!(matches!(h.state().stage, ContainerStage::Done { picked: 1, .. }));
    click(&mut h, "Convert another file");
    assert!(matches!(h.state().stage, ContainerStage::Pick));

    let h = done("car.frf", false);
    assert!(disabled(&h, "Identify and create project…"), "identifying needs the service");
    assert!(!disabled(&h, "Save as…"));
    let h = done("car.ols", true);
    assert!(h.query_by_label("Identify and create project…").is_none());
}

#[test]
fn closing_the_container_window_forgets_the_chosen_file() {
    let mut h = done("car.frf", true);
    click(&mut h, "Close window");
    assert!(!h.state().open);
    assert!(matches!(h.state().stage, ContainerStage::Pick));
}

#[test]
fn the_export_check_reports_each_outcome_and_fixes_only_after_a_proposal() {
    let (_dir, p) = project(true);
    let original = p.original(0).unwrap().to_vec();
    let mut check = ExportCheck::new(fake(), &p, &original);
    assert_eq!(check.outcome(), None);
    assert!(!check.has_result());

    let (rx, reply) = Background::waiting();
    check.stage = CheckStage::Checking(rx);
    check.take_reply(&p);
    assert_eq!(check.outcome(), None, "still waiting");
    drop(reply);
    check.take_reply(&p);
    assert_eq!(check.outcome().as_deref(), Some("cannot be checked online: the check stopped without an answer"));
    assert!(!check.has_result() && !check.proposes_corrections());

    let (fake, _) = le_services::testing::FakeServices::new().shared();
    *fake.checksum_changes.lock().unwrap() = Some(vec![]);
    let result = ChecksumPreview::check(&*fake, &check.context, &check.element, &original, &original, true);
    check.stage = CheckStage::Checking(Background::finished(result));
    check.take_reply(&p);
    assert_eq!(check.outcome().as_deref(), Some("verified by the online service"));
    assert!(check.has_result() && !check.proposes_corrections());
    assert!(check.fix(&original, &original).is_err());
    assert!(check.export_copy(&original, &original).is_err());

    assert!(check.matches(&p, &original));
    let mut other = original.clone();
    other[0] ^= 1;
    assert!(!check.matches(&p, &other), "the bytes changed since the dialog opened");
    std::fs::write(p.root().join("checksums.json"), b"{").unwrap();
    assert!(!check.matches(&p, &original), "the original lost its evidence");
}

#[test]
fn the_export_check_is_unavailable_without_stock_evidence() {
    let (_dir, p) = project(false);
    let mut check = ExportCheck::new(fake(), &p, p.original(0).unwrap());
    assert!(!check.matches(&p, p.original(0).unwrap()));
    let mut h = Harness::new_ui(|ui| {
        assert!(!check.show(ui, true, true, &mut None));
    });
    h.run_steps(3);
    h.get_by_label_contains("Checksum check unavailable.");
}
