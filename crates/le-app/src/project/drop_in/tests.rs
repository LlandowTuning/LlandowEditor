use super::*;

#[test]
fn winols_drops_always_describe_a_project_import() {
    let paths = [PathBuf::from("one.OLS"), PathBuf::from("two.ols")];
    assert!(!all_ols(&[]));
    assert_eq!(hover_text(&paths[..1], false), "Drop to import a WinOLS project");
    assert_eq!(hover_text(&paths[..1], true), hover_text(&paths[..1], false));
    for project_open in [false, true] {
        let notice = hover_text(&paths, project_open);
        assert!(notice.contains("2 WinOLS projects"));
        assert!(!notice.contains("upload") && !notice.contains("online"));
    }
    assert!(!all_ols(&[paths[0].clone(), "other.bin".into()]));
}

#[test]
fn managed_winols_batch_goes_to_workspace_without_starting_a_local_import() {
    let mut app = crate::tests::app(&egui::Context::default());
    app.session.managed = true;
    app.drop_file("single.OLS".into());
    assert_eq!(app.asks.pop(), Some(crate::windows::Ask::ImportOls(vec!["single.OLS".into()])));
    app.import_ols_projects(vec!["one.OLS".into(), "other.bin".into()]);
    assert!(app.asks.is_empty());
    let paths = vec![PathBuf::from("one.OLS"), PathBuf::from("two.ols")];
    app.import_ols_projects(paths.clone());
    assert_eq!(app.asks, vec![crate::windows::Ask::ImportOls(paths)]);
    assert!(app.tools.ols_import.is_none() && app.tools.incoming.is_none());
}

#[test]
fn a_smaller_file_is_placed_and_the_rest_kept() {
    let base = vec![0xAAu8; 16];
    let out = fit(&[1, 2, 3, 4], 16, 4, Some(&base), 0xFF);
    assert_eq!(&out[..4], &[0xAA; 4]);
    assert_eq!(&out[4..8], &[1, 2, 3, 4]);
    assert_eq!(&out[8..], &[0xAA; 8]);
    let out = fit(&[1, 2, 3, 4], 8, 0, None, 0xFF);
    assert_eq!(out, vec![1, 2, 3, 4, 0xFF, 0xFF, 0xFF, 0xFF]);
}

#[test]
fn a_larger_file_is_cut_where_it_overhangs() {
    let file: Vec<u8> = (0..10).collect();
    // Negative place: the file's first 3 bytes are cut.
    let p = placement(10, 4, -3);
    assert_eq!(p, Placement { file: 3..7, project: 0..4 });
    assert_eq!((p.cut_front(), p.cut_back(10), p.uncovered(4)), (3, 3, 0));
    assert_eq!(fit(&file, 4, -3, None, 0), vec![3, 4, 5, 6]);
    // Off the end entirely.
    assert!(placement(10, 4, 8).project.is_empty());
    assert!(placement(10, 4, -20).project.is_empty());
}

// Tests supply known offsets directly. Only the gateway finds placements.
impl ImportWizard {
    pub(crate) fn with_fixture(project: &Project, path: &Path, offset: i64) -> Result<Self, String> {
        let image = crate::project::formats_io::read_image(path, 0)?;
        let suggestion = Suggestion { offset, why: "Test placement".into() };
        Self::build(project, path, image.layout, image.bytes, vec![suggestion])
    }
}

#[test]
fn a_placement_must_have_the_exact_score_on_the_supplied_parent() {
    use le_services::project_import::{Format, Input, Placement as Match, Request};
    let parent = pattern(0x4000);
    let mut file = vec![0x5A; 0x400];
    file.extend_from_slice(&parent);
    let mut answer = crate::flow_tests::proposal("active", file.clone());
    answer.images[0].placements.push(Match { offset: -0x400, same: parent.len(), compared: parent.len() });
    let req = Request {
        element: "active".into(),
        inputs: vec![Input { format: Format::Bin, bytes: Arc::new(file) }, Input { format: Format::Parent, bytes: Arc::new(parent) }],
        retain_inputs: true,
        responsibility_accepted: false,
        order: None,
    };
    answer.check(&req).unwrap();
    answer.images[0].placements[0].same -= 1;
    assert!(answer.check(&req).is_err());
}

#[test]
fn offsets_read_as_hex_with_a_sign() {
    assert_eq!(parse_offset("0x10000"), Some(0x10000));
    assert_eq!(parse_offset("-0x8000"), Some(-0x8000));
    assert_eq!(parse_offset("ff"), Some(255));
    assert_eq!(parse_offset("zz"), None);
    assert_eq!(parse_offset("0x-2"), None);
    assert_eq!(parse_offset("--8000000000000000"), None);
    assert_eq!(hex_offset(-0x400), "-0x400");
}

fn temp(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lt-drop-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

#[test]
fn dropped_files_are_told_apart() {
    assert_eq!(classify(std::path::Path::new("sample.LTPLUGIN")), Kind::PluginPackage);
    let bin = temp("a.bin", &[0u8, 1, 2, 0xFF, 0x10]);
    assert_eq!(classify(&bin), Kind::Image(FileFormat::Binary));
    let hex = temp("a.txt", b":020000040000FA\n:10000000000102030405060708090A0B0C0D0E0F78\n:00000001FF\n");
    assert_eq!(classify(&hex), Kind::Image(FileFormat::IntelHex));
    let csv = temp("maps.csv", b"Name;Id;Fieldvalues.StartAddr;\n");
    assert_eq!(classify(&csv), Kind::Csv);
    // A definition file, by what it says it is or by its ending (the reader then says what is wrong with it).
    let ltdef = temp("maps.ltdef", b"{ \"format\": \"ltdef\", \"formatVersion\": { \"major\": 1 } }");
    assert_eq!(classify(&ltdef), Kind::Maps);
    let broken = temp("broken.ltdef", b"not json at all");
    assert_eq!(classify(&broken), Kind::Maps);
    let old = temp("old.json", b"{ \"format\": \"lteditor.pack\", \"formatVersion\": 1 }");
    assert!(matches!(classify(&old), Kind::Unknown(_)), "the old pack file is no longer read");
    assert!(hover_text(std::slice::from_ref(&ltdef), true).contains("Map definition"));
    let a2l = temp("defs.a2l", b"ASAP2_VERSION 1 60\n");
    assert_eq!(classify(&a2l), Kind::Hosted(Format::A2l));
    let other = temp("other.csv", b"a,b,c\n1,2,3\n");
    assert_eq!(classify(&other), Kind::Csv);
    let measurements = temp("run.txt", b"time\trpm\n0.01\t1200\n");
    assert_eq!(classify(&measurements), Kind::Log);
    let mdf = temp("measurement.dat", b"MDF     3.10    ");
    assert_eq!(classify(&mdf), Kind::Log);
    for ext in ["mf4", "MDF", "mlg", "ltcapture", "maxxecu-log", "maxxlog", "MSL", "log", "tsv"] {
        let binary = temp(&format!("run.{ext}"), &vec![0; 8192]);
        assert_eq!(classify(&binary), Kind::Log);
    }
    let text = temp("notes.txt", b"just some words\n");
    assert!(matches!(classify(&text), Kind::Unknown(_)));
    let pdf = temp("report.pdf", b"%PDF-1.7\n\x00\x01binary");
    assert!(matches!(classify(&pdf), Kind::Unknown(w) if w.contains("PDF")));
    let tiny = temp("coding.dat", &[0u8, 1, 2, 3]);
    assert!(matches!(classify(&tiny), Kind::Unknown(w) if w.contains("too few")));
    let big = temp("dump.dat", &vec![0xA5u8; 8192]);
    assert_eq!(classify(&big), Kind::Image(FileFormat::Binary));
    let dir = std::env::temp_dir().join(format!("lt-drop-{}-p.ltproj", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(classify(&dir), Kind::Project);
}

use egui_kittest::kittest::{NodeT, Queryable};

struct State {
    wizard: ImportWizard,
    project: Project,
    outcome: Option<Outcome>,
    pending: Option<&'static str>,
    _dir: PathBuf,
}

fn pattern(n: usize) -> Vec<u8> {
    (0..n as u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect()
}

fn project_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lt-import-wizard-{}", le_core::maps::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn harness(project: Project, dir: PathBuf, file: &Path, offset: i64) -> egui_kittest::Harness<'static, State> {
    let wizard = ImportWizard::with_fixture(&project, file, offset).unwrap();
    let state = State { wizard, project, outcome: None, pending: None, _dir: dir };
    egui_kittest::Harness::builder().with_size(egui::vec2(1100.0, 900.0)).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, s: &mut State| {
            if s.outcome.is_none() {
                s.outcome = s.wizard.show(ui.ctx(), &mut s.project, s.pending);
            }
        },
        state,
    )
}

fn run(h: &mut egui_kittest::Harness<'static, State>) {
    h.run();
    h.run();
}

#[test]
fn one_selected_version_keeps_source_dates_and_the_users_destination_parent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("existing.ltproj");
    let mut project = Project::create(&root, "Existing", vec![1; 4096]).unwrap();
    let original = project.root_version_id().to_owned();
    let path = dir.path().join("stage.bin");
    std::fs::write(&path, vec![2; 4096]).unwrap();
    let mut w = ImportWizard::with_fixture(&project, &path, 0).unwrap();
    w.source_dates = Some((1_704_067_200, 1_704_067_209));
    let id = w.finish(&mut project).unwrap().id;
    project.close();
    let p = Project::open_read_only(&root).unwrap();
    let v = p.version(&id).unwrap();
    assert_eq!(v.display_parent_id(), Some(original.as_str()));
    assert_eq!(v.created_at, "2024-01-01T00:00:00Z");
    assert_eq!(v.source_changed_at(), Some("2024-01-01T00:00:09Z"));
    assert_eq!(p.version(&original).unwrap().source_changed_at(), None);
}

#[test]
fn version_import_waits_for_open_forms_only_when_resizing() {
    let dir = project_dir();
    let project = Project::create(&dir.join("w.ltproj"), "w", vec![0u8; 4096]).unwrap();
    let file = dir.join("larger.bin");
    std::fs::write(&file, vec![1u8; 8192]).unwrap();
    let mut h = harness(project, dir, &file, 0);
    let s = h.state_mut();
    s.pending = Some("the map edit");
    s.wizard.grow = true;
    s.wizard.grow_confirmed = true;
    run(&mut h);
    h.get_by_label_contains("Finish or cancel the map edit");
    assert!(h.get_by_label("Import now").accesskit_node().is_disabled());
    assert_eq!(h.state().project.working(0).unwrap().len(), 4096);
    h.state_mut().wizard.grow = false;
    run(&mut h);
    assert!(!h.get_by_label("Import now").accesskit_node().is_disabled());
    let s = h.state_mut();
    s.wizard.grow = true;
    s.pending = None;
    run(&mut h);
    assert!(!h.get_by_label("Import now").accesskit_node().is_disabled());
}

#[test]
fn import_review_searches_all_301_touched_maps_and_distinguishes_overlapping_packs() {
    use le_core::maps::{MapDef, Origin, Pack};
    let dir = tempfile::tempdir().unwrap();
    let mut project = Project::create(&dir.path().join("review.ltproj"), "Review", vec![0; 4096]).unwrap();
    let element = &project.active_element().element_id;
    let map = |name: &str, at| MapDef::new(name, element, at, 1, 1, le_core::DataMode::U8);
    let mut first = Pack::new("Base maps", Origin::User);
    first.maps = (0..299).map(|i| map(&format!("Table {i}"), i)).collect();
    first.maps.push(map("Boost limit", 0xBBC));
    let mut last = Pack::new("Final calibration", Origin::User);
    let last_id = last.pack_id.clone();
    last.maps.push(map("Boost limit", 0xBBC));
    project.save_pack(first).unwrap();
    project.save_pack(last).unwrap();
    let file = dir.path().join("tuned.bin");
    std::fs::write(&file, vec![1; 4096]).unwrap();
    let mut h = harness(project, dir.path().to_owned(), &file, 0);
    run(&mut h);
    h.get_by_label("Next >").click();
    run(&mut h);
    h.get_by_label("301 maps of the enabled packs touched.");
    h.get_by_label("Maps touched").scroll_to_me();
    run(&mut h);
    h.get_by_label("Maps touched").click();
    run(&mut h);
    h.get_by_label("301 of 301 shown");
    assert!(h.query_by_label("Boost limit").is_none(), "offscreen rows are virtualised");

    let search = |h: &mut egui_kittest::Harness<'static, State>, query: &str| {
        h.get_by_label("Search maps").click();
        run(h);
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
        h.get_by_label("Search maps").type_text(query);
        run(h);
    };
    search(&mut h, "0xBbC");
    h.get_by_label("2 of 301 shown");
    assert_eq!(h.get_all_by_label("Boost limit").count(), 2);
    h.get_by_label("#1 · Base maps");
    h.get_by_label("#2 · Final calibration");
    search(&mut h, "FINAL");
    h.get_by_label("1 of 301 shown");
    h.get_by_label("Boost limit");
    h.get_by_label("0xBBC");
    h.get_by_label("#2 · Final calibration");

    // Another editor can change pack visibility while this review is open.
    h.state_mut().project.set_pack_enabled(&last_id, false).unwrap();
    run(&mut h);
    h.get_by_label("0 of 300 shown");
    h.get_by_label("No matching maps.");
    h.get_by_label("Clear").click();
    run(&mut h);
    h.get_by_label("300 of 300 shown");
    search(&mut h, "bOoSt");
    h.get_by_label("1 of 300 shown");
    h.get_by_label("#1 · Base maps");
    assert!(h.state().outcome.is_none());
    assert_eq!(h.state().project.versions().versions.len(), 1);
}

#[test]
fn import_review_rechecks_the_search_when_the_file_moves_without_a_pack_change() {
    use le_core::maps::{MapDef, Origin, Pack};
    let dir = tempfile::tempdir().unwrap();
    let mut project = Project::create(&dir.path().join("place.ltproj"), "Placement", vec![0; 4096]).unwrap();
    let mut pack = Pack::new("Calibration", Origin::User);
    for (name, address) in [("First", 0x100), ("Second", 0x900)] {
        pack.maps.push(MapDef::new(name, &project.active_element().element_id, address, 1, 1, le_core::DataMode::U8));
    }
    project.save_pack(pack).unwrap();
    let file = dir.path().join("partial.bin");
    std::fs::write(&file, vec![1; 1024]).unwrap();
    let mut h = harness(project, dir.path().to_owned(), &file, 0);
    h.state_mut().wizard.step = Step::Properties;
    h.state_mut().wizard.maps.query = "First".into();
    run(&mut h);
    assert_eq!(h.state().wizard.maps.filtered.as_deref(), Some(&[0][..]));
    let s = h.state_mut();
    s.wizard.offset = 0x800;
    s.wizard.offset_text = hex_offset(s.wizard.offset);
    s.wizard.refit(&s.project);
    run(&mut h);
    let review = &h.state().wizard.maps;
    assert_eq!(review.rows.len(), 1);
    assert_eq!(review.rows[0].name, "Second");
    assert_eq!(review.filtered.as_deref(), Some(&[][..]));
}

#[test]
fn a_same_length_file_shows_its_changes_then_imports() {
    let dir = project_dir();
    let mut project = Project::create(&dir.join("w.ltproj"), "w", vec![0u8; 4096]).unwrap();
    project
        .set_identity(serde_json::json!({ "status": "unknown", "evidence": [
                { "kind": "BoschSoftware", "value": "1037359462", "offset": 256, "length": 10 } ] }))
        .unwrap();
    let e = project.manifest().elements[0].element_id.clone();
    let mut pack = le_core::maps::Pack::new("p", le_core::maps::Origin::User);
    pack.maps = vec![le_core::maps::MapDef::new("Boost limit", &e, 0x200, 4, 1, le_core::DataMode::U8)];
    project.save_pack(pack).unwrap();
    let mut bytes = vec![0u8; 4096];
    bytes[0x200] = 9;
    bytes[0x201] = 9;
    bytes[0x800] = 1;
    let file = dir.join("tuned.bin");
    std::fs::write(&file, &bytes).unwrap();
    let mut h = harness(project, dir, &file, 0);
    run(&mut h);
    h.get_by_label("The file is the same length as the project.");
    assert!(h.query_by_label("Version already exists").is_none());
    h.get_by_label("Next >").click();
    run(&mut h);
    h.get_by_label_contains("2 changed ranges, 3 bytes");
    h.get_by_label_contains("1 map of the enabled packs touched");
    h.get_by_label_contains("Bosch software 1037359462 at 0x100");
    assert_eq!(h.state().project.versions().versions.len(), 1, "nothing is added before Import");
    h.get_by_label("Import").click();
    run(&mut h);
    let s = h.state();
    let Some(Outcome::Imported(Imported { id, pending: None, .. })) = &s.outcome else { panic!("{:?} {:?}", s.outcome, s.wizard.problem) };
    let v = s.project.version(id).unwrap();
    assert_eq!(v.name, "tuned");
    assert_eq!(s.project.version_import_path(id), file.to_str());
    assert!(v.notes.starts_with("Imported from file:"), "{}", v.notes);
    assert_eq!(*s.project.version_bytes(id, 0).unwrap(), bytes);
}

#[cfg(feature = "render-tests")]
#[test]
fn render_project_import() {
    let Some(out) = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from) else { return };
    let dir = tempfile::tempdir().unwrap();
    let original = pattern(0x4000);
    let project = Project::create(&dir.path().join("golf.ltproj"), "Golf GTD", original.clone()).unwrap();
    let mut file_bytes = original[0x400..].to_vec();
    file_bytes[0x100] ^= 0xFF;
    let file = dir.path().join("partial.bin");
    std::fs::write(&file, &file_bytes).unwrap();
    let mut h = harness(project, dir.path().to_owned(), &file, 0x400);
    h.set_size(egui::vec2(900., 680.));
    h.state_mut().wizard.path = r"C:\Projects\Golf GTD\partial.bin".into();
    h.state_mut().wizard.description = "Partial read".into();
    for step in ["information", "size", "properties"] {
        run(&mut h);
        h.render().unwrap().save(out.join(format!("project-import-{step}.png"))).unwrap();
        if step != "properties" {
            h.get_by_label("Next >").click();
        }
    }
}

#[test]
fn a_smaller_file_is_placed_where_its_content_matches() {
    let dir = project_dir();
    let original = pattern(0x4000);
    let project = Project::create(&dir.join("w.ltproj"), "w", original.clone()).unwrap();
    // The file lacks the project's first 0x400 bytes and has one change.
    let mut short = original[0x400..].to_vec();
    short[0x100] ^= 0xFF;
    let file = dir.join("partial.bin");
    std::fs::write(&file, &short).unwrap();
    let mut h = harness(project, dir, &file, 0x400);
    assert_eq!(h.state().wizard.offset, 0x400);
    run(&mut h);
    h.get_by_label_contains("smaller than the project");
    h.get_by_label("15360 bytes at 0x400–0x3FFF");
    h.get_by_label("Next >").click();
    run(&mut h);
    h.get_by_label_contains("go to project 0x400–0x3FFF");
    h.get_by_label_contains("1024 project bytes are not in the file");
    h.get_by_label("Next >").click();
    run(&mut h);
    h.get_by_label_contains("1 changed range, 1 bytes");
    h.get_by_label("Import").click();
    run(&mut h);
    let s = h.state();
    let Some(Outcome::Imported(Imported { id, pending: None, .. })) = &s.outcome else { panic!("{:?}", s.outcome) };
    let mut expected = original;
    expected[0x500] ^= 0xFF;
    assert_eq!(*s.project.version_bytes(id, 0).unwrap(), expected, "the start comes from the Original");
}

#[test]
fn a_larger_file_is_cut_and_a_copy_already_held_is_offered_instead() {
    let dir = project_dir();
    let original = pattern(0x4000);
    let project = Project::create(&dir.join("w.ltproj"), "w", original.clone()).unwrap();
    let mut long = vec![0x11u8; 0x200];
    long.extend_from_slice(&original);
    long.extend_from_slice(&[0x22u8; 0x100]);
    let file = dir.join("bigger.bin");
    std::fs::write(&file, &long).unwrap();
    let mut h = harness(project, dir, &file, -0x200);
    assert_eq!(h.state().wizard.offset, -0x200);
    assert_eq!(h.state().wizard.bytes, original);
    run(&mut h);
    h.get_by_label_contains("larger than the project");
    h.get_by_label("768 bytes of the file fall outside this range.");
    h.get_by_label("Version already exists");
    h.get_by_label("Next >").click();
    run(&mut h);
    h.get_by_label_contains("768 bytes of the file are cut off: 512 at its start and 256 at its end");
    h.get_by_label("< Back").click();
    run(&mut h);
    h.get_by_label_contains("Cancel import and open").click();
    run(&mut h);
    let s = h.state();
    let root = s.project.root_version_id().to_string();
    assert_eq!(s.outcome, Some(Outcome::OpenExisting(root)));
    assert_eq!(s.project.versions().versions.len(), 1);
}

#[test]
fn cancelling_adds_nothing() {
    let dir = project_dir();
    let project = Project::create(&dir.join("w.ltproj"), "w", vec![0u8; 4096]).unwrap();
    let file = dir.join("same.bin");
    std::fs::write(&file, vec![1u8; 4096]).unwrap();
    let mut h = harness(project, dir, &file, 0);
    run(&mut h);
    h.get_by_label("Cancel").click();
    run(&mut h);
    assert_eq!(h.state().outcome, Some(Outcome::Cancelled));
    assert_eq!(h.state().project.versions().versions.len(), 1);
}

/// A real EDC17 file and a tuned file of the same length, when
/// `LLANDOWEDITOR_TEST_EDC17_ORIGINAL` and `LLANDOWEDITOR_TEST_EDC17_TUNED`
/// name them (files of your own; the test skips without them).
#[test]
fn real_edc17_files_import_whole_and_cut() {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_file());
    let (Some(original), Some(stage1)) = (var("LLANDOWEDITOR_TEST_EDC17_ORIGINAL"), var("LLANDOWEDITOR_TEST_EDC17_TUNED")) else {
        eprintln!("skipped: set LLANDOWEDITOR_TEST_EDC17_ORIGINAL and LLANDOWEDITOR_TEST_EDC17_TUNED to run it");
        return;
    };
    assert_eq!(classify(&stage1), Kind::Image(FileFormat::Binary));
    let dir = project_dir();
    let report = dir.join("report.pdf");
    std::fs::write(&report, b"%PDF-1.4\n").unwrap();
    assert!(matches!(classify(&report), Kind::Unknown(_)));
    let ori = std::fs::read(&original).unwrap();
    let tuned = std::fs::read(&stage1).unwrap();
    let mut project = Project::create(&dir.join("bmw.ltproj"), "bmw", ori.clone()).unwrap();
    // Whole file: same length, imported as is.
    let mut w = ImportWizard::with_fixture(&project, &stage1, 0).unwrap();
    assert!(!w.size_differs());
    assert!(w.duplicate.is_none());
    assert!(!w.name.is_empty());
    let id = w.finish(&mut project).unwrap().id;
    assert_eq!(*project.version_bytes(&id, 0).unwrap(), tuned);
    // The same file again is found as that version.
    let w = ImportWizard::with_fixture(&project, &stage1, 0).unwrap();
    assert_eq!(w.duplicate.as_ref().map(|d| d.0.as_str()), Some(id.as_str()));
    // A read without the first 64 KiB is placed back at 0x10000.
    let cut = dir.join("stage1-from-10000.bin");
    std::fs::write(&cut, &tuned[0x10000..]).unwrap();
    let w = ImportWizard::with_fixture(&project, &cut, 0x10000).unwrap();
    assert!(w.size_differs());
    assert_eq!(w.offset, 0x10000);
    assert_eq!(&w.bytes[0x10000..], &tuned[0x10000..]);
    // The parent is the working copy's version, which is the Original here.
    assert_eq!(&w.bytes[..0x10000], &ori[..0x10000]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_larger_file_can_make_the_project_larger_and_go_in_whole() {
    let dir = project_dir();
    let original = pattern(0x4000);
    let mut project = Project::create(&dir.join("w.ltproj"), "w", original.clone()).unwrap();
    // The file is the project with 0x1000 more bytes at its end.
    let mut long = original.clone();
    long.extend((0..0x1000u32).map(|i| (i % 251) as u8));
    long[0x10] ^= 1;
    let file = dir.join("full.bin");
    std::fs::write(&file, &long).unwrap();
    let mut w = ImportWizard::with_fixture(&project, &file, 0).unwrap();
    assert_eq!(w.offset, 0);
    w.grow = true;
    assert_eq!(w.grow_plan(), Resize { front: 0, back: 0x1000, fill: 0xFF });
    assert!(w.finish(&mut project).unwrap_err().contains("Tick"), "not without the tick");
    assert_eq!(project.manifest().elements[0].length, 0x4000);
    w.grow_confirmed = true;
    let id = w.finish(&mut project).unwrap().id;
    assert_eq!(project.manifest().elements[0].length, 0x5000);
    assert_eq!(*project.version_bytes(&id, 0).unwrap(), long, "the whole file");
    let root = project.root_version_id().to_string();
    let mut grown = original;
    grown.extend(std::iter::repeat_n(0xFFu8, 0x1000));
    assert_eq!(*project.version_bytes(&root, 0).unwrap(), grown, "the first import grew with FF");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn review_empty_placement_blocks_import_until_corrected() {
    fn enter_place(h: &mut egui_kittest::Harness<'static, State>, place: &str) {
        h.get_by_label("Place (hex)").click();
        run(h);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.get_by_label("Place (hex)").type_text(place);
        run(h);
        assert_eq!(h.state().wizard.offset_text, place);
    }

    let dir = tempfile::tempdir().unwrap();
    let project = Project::create(&dir.path().join("sample.ltproj"), "Sample", vec![0x31; 4096]).unwrap();
    let file = dir.path().join("partial.bin");
    std::fs::write(&file, vec![0x42; 2048]).unwrap();
    let mut h = harness(project, dir.path().to_owned(), &file, 0);
    run(&mut h);
    h.get_by_label("Next >").click();
    run(&mut h);
    h.get_by_label("Fill with FF (erased flash)").click();
    run(&mut h);
    assert_eq!(h.state().wizard.fill, Fill::Byte(0xFF));
    for (place, message) in
        [("1000", "none of the file lands"), ("-800", "none of the file lands"), ("1001", "Enter a hex place"), ("zz", "Enter a hex place")]
    {
        enter_place(&mut h, place);
        h.get_by_label_contains(message);
        assert!(h.get_by_label("Import now").accesskit_node().is_disabled());
        assert!(h.get_by_label("Next >").accesskit_node().is_disabled());
        let s = h.state_mut();
        assert!(s.wizard.finish(&mut s.project).unwrap_err().contains(message));
        assert_eq!(s.project.versions().versions.len(), 1);
    }
    // The last address still leaves one byte of overlap.
    enter_place(&mut h, "fff");
    assert!(!h.get_by_label("Import now").accesskit_node().is_disabled());
    h.get_by_label("Import now").click();
    run(&mut h);
    let s = h.state();
    let Some(Outcome::Imported(Imported { id, pending: None, .. })) = &s.outcome else { panic!("{:?}", s.outcome) };
    let image = s.project.version_bytes(id, 0).unwrap();
    assert_eq!(&image[..4095], &[0xFF; 4095]);
    assert_eq!(image[4095], 0x42);
}

#[test]
fn growth_confirmation_and_preview_follow_the_whole_file_instead_of_the_cut_copy() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::create(&dir.path().join("sample.ltproj"), "Sample", vec![0x31; 4096]).unwrap();
    let file = dir.path().join("larger.bin");
    let mut bytes = vec![0x31; 4096];
    bytes.extend([0x42; 2048]);
    std::fs::write(&file, bytes).unwrap();
    let mut h = harness(project, dir.path().to_owned(), &file, 0);
    run(&mut h);
    h.get_by_label("Version already exists");
    h.get_by_label("Next >").click();
    run(&mut h);
    h.get_by_label("Make the project larger to hold the whole file").click();
    run(&mut h);
    assert!(h.get_by_label("Import now").accesskit_node().is_disabled());
    assert!(h.get_by_label("Next >").accesskit_node().is_disabled());
    h.get_by_label("< Back").click();
    run(&mut h);
    assert!(h.query_by_label("Version already exists").is_none());
    assert!(h.get_by_label("Import now").accesskit_node().is_disabled());
    h.get_by_label("Next >").click();
    run(&mut h);
    assert_eq!(h.state().wizard.step, Step::Size);
    h.state_mut().wizard.grow_confirmed = true;
    run(&mut h);
    assert!(!h.get_by_label("Import now").accesskit_node().is_disabled());
    h.get_by_label("Next >").click();
    run(&mut h);
    h.get_by_label("Source file 8-bit sum");
    h.get_by_label_contains("The whole file goes to 0x0–0x17FF");
    assert!(h.query_by_label_contains("The bytes are the same").is_none());
    assert!(h.query_by_label_contains("already holds exactly").is_none());
    assert_eq!(h.state().project.active_element().length, 4096);
}

#[test]
fn disjoint_file_can_only_be_imported_by_confirming_growth() {
    let dir = tempfile::tempdir().unwrap();
    let mut project = Project::create(&dir.path().join("sample.ltproj"), "Sample", vec![0x31; 4096]).unwrap();
    let file = dir.path().join("larger.bin");
    std::fs::write(&file, vec![0x42; 8192]).unwrap();
    let mut wizard = ImportWizard::with_fixture(&project, &file, 4096).unwrap();
    assert!(wizard.finish(&mut project).unwrap_err().contains("none of the file lands"));
    wizard.grow = true;
    assert!(wizard.finish(&mut project).unwrap_err().contains("Tick"));
    assert_eq!(project.versions().versions.len(), 1);
    assert_eq!(project.active_element().length, 4096);
    wizard.grow_confirmed = true;
    let id = wizard.finish(&mut project).unwrap().id;
    let image = project.version_bytes(&id, 0).unwrap();
    assert_eq!(&image[..4096], &[0x31; 4096]);
    assert_eq!(&image[4096..], &[0x42; 8192]);
}

#[test]
fn retry_after_import_only_updates_details_of_the_committed_version() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Example.ltproj");
    let mut project = Project::create(&root, "Example", vec![1; 4096]).unwrap();
    let path = dir.path().join("stage.bin");
    std::fs::write(&path, vec![2; 4096]).unwrap();
    let mut wizard = ImportWizard::with_fixture(&project, &path, 0).unwrap();
    wizard.extras.output_ps = "150".into();
    let meta = root.join(le_core::project::versions::VERSION_DETAILS);
    std::fs::write(&meta, b"invalid details").unwrap();
    let saved = wizard.finish(&mut project).unwrap();
    let mut pending = saved.pending.unwrap();
    pending.problem.clear();
    assert!(!pending.retry(&mut project));
    assert!(pending.problem.contains(le_core::project::versions::VERSION_DETAILS), "{}", pending.problem);
    assert_eq!(std::fs::read(&meta).unwrap(), b"invalid details", "nothing is written over it");
    assert_eq!(project.versions().versions.len(), 2);
    std::fs::remove_file(&meta).unwrap();
    assert!(pending.retry(&mut project));
    let reopened = Project::open_read_only(&root).unwrap();
    assert_eq!(reopened.versions().versions.len(), 2);
    assert_eq!(reopened.version_extras(&saved.id).output_ps, "150");
    assert_eq!(reopened.version_import_path(&saved.id), path.to_str());
    assert!(reopened.version_extras(reopened.root_version_id()).is_empty());
}

#[test]
fn the_resize_preview_names_removed_patches_and_mirror_pairs() {
    let mut report = ResizeReport {
        old_length: 16,
        new_length: 32,
        versions: 1,
        maps_moved: 0,
        maps_removed: Vec::new(),
        patches_moved: 0,
        patches_removed: Vec::new(),
        symbols_moved: 0,
        symbols_removed: Vec::new(),
        fault_tables_moved: 0,
        fault_tables_removed: Vec::new(),
        mirrors_moved: 0,
        mirrors_removed: Vec::new(),
        notes_moved: 0,
        notes_removed: 0,
        backup: PathBuf::new(),
    };
    assert!(removed_lines(&report).is_empty());
    report.patches_removed = vec!["Speed limiter off".into()];
    assert_eq!(removed_lines(&report), ["Removed: 1 patches (Speed limiter off) and 0 mirror pairs ()."]);
    report.patches_removed.clear();
    report.mirrors_removed = vec!["Boost copy".into()];
    assert_eq!(removed_lines(&report), ["Removed: 0 patches () and 1 mirror pairs (Boost copy)."]);
    report.patches_removed = vec!["Speed limiter off".into()];
    assert_eq!(removed_lines(&report), ["Removed: 1 patches (Speed limiter off) and 1 mirror pairs (Boost copy)."]);
}

#[test]
fn a_file_that_looks_badly_read_is_said_before_it_is_imported() {
    let line = "The second half of this file is identical to the first (2 x 8 KiB).";
    for (file, warned) in [(pattern(0x2000).repeat(2), true), (pattern(0x3000), false)] {
        let dir = project_dir();
        let project = Project::create(&dir.join("P.ltproj"), "P", pattern(0x4000)).unwrap();
        let path = dir.join("read.bin");
        std::fs::write(&path, file).unwrap();
        let mut h = harness(project, dir, &path, 0);
        crate::project::read_check::tests::run_until(&mut h, |s| s.wizard.read_check.done());
        assert_eq!(h.query_by_label_contains(line).is_some(), warned);
        // It only warns: the file can still be imported.
        assert!(!h.get_by_label("Import now").accesskit_node().is_disabled());
    }
}
