use super::*;
use crate::EditorWindow;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use le_core::DataMode;
use le_core::maps::{Origin, Pack};
use le_core::project::VersionProps;

const LEN: usize = 4096;

/// "this": a pack with Boost (4 × 4 at 0x100) and Fuel (4 × 4 at 0x200), and
/// the versions "Stage 1" (two Boost cells raised) and "Stage 2" (one Fuel cell).
fn this_project(dir: &std::path::Path) -> (Project, Pack) {
    let mut p = Project::create(&dir.join("this.ltproj"), "this", vec![10u8; LEN]).unwrap();
    let element = p.active_element().element_id.clone();
    let mut pack = Pack::new("Maps", Origin::User);
    pack.maps.push(MapDef::new("Boost", &element, 0x100, 4, 4, DataMode::U8));
    pack.maps.push(MapDef::new("Fuel", &element, 0x200, 4, 4, DataMode::U8));
    p.save_pack(pack.clone()).unwrap();
    p.write(0, 0x100, &[15, 30]).unwrap();
    p.save_version(VersionProps::named("Stage 1")).unwrap();
    p.write(0, 0x100, &[10, 10]).unwrap();
    p.write(0, 0x200, &[13]).unwrap();
    p.save_version(VersionProps::named("Stage 2")).unwrap();
    (p, pack)
}

fn version(p: &Project, name: &str) -> SideRef {
    let v = p.versions().versions.iter().find(|v| v.name == name).unwrap();
    SideRef::Version(v.version_id.clone())
}

/// Another project holding the same pack's maps, moved to its own memory, with
/// its own maps given by `change`.
fn other_project(dir: &std::path::Path, name: &str, pack: &Pack, change: impl FnOnce(&mut Pack)) -> SideRef {
    let root = dir.join(format!("{name}.ltproj"));
    let mut p = Project::create(&root, name, vec![10u8; LEN]).unwrap();
    let element = p.active_element().element_id.clone();
    let mut pack = pack.clone();
    for m in &mut pack.maps {
        m.element_id.clone_from(&element);
    }
    change(&mut pack);
    p.save_pack(pack).unwrap();
    let version = p.versions().versions[0].version_id.clone();
    SideRef::Other { root, version }
}

struct Fixture {
    dir: tempfile::TempDir,
    project: Project,
    pack: Pack,
    grid: HexGrid,
    cm: CompareMany,
    ctx: egui::Context,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let (project, pack) = this_project(dir.path());
    let grid = HexGrid::new(le_core::Image::new(project.working(0).unwrap().to_vec()));
    let mut cm = CompareMany::default();
    cm.open(&project, None, None);
    Fixture { dir, project, pack, grid, cm, ctx: egui::Context::default() }
}

impl Fixture {
    /// Compare the working copy with `sides`.
    fn compare(&mut self, sides: &[SideRef]) {
        for (i, side) in sides.iter().enumerate() {
            self.cm.toggle(side.clone(), &format!("side {}", i + 2));
        }
        self.cm.start(&self.project, &self.grid, &self.ctx);
        self.cm.wait();
    }

    fn cells(&self, map: &str) -> Vec<Across> {
        let report = self.cm.report().expect("a result");
        let row = (0..report.rows.len()).find(|&r| report.map(r).name == map).unwrap();
        report.rows[row].cells.clone()
    }
}

fn differs(cells: usize, max: f64) -> Across {
    Across::Differs { cells, axes: false, max_delta: Some(max) }
}

#[test]
fn versions_say_same_or_how_many_cells_differ_and_by_how_much() {
    let mut f = fixture();
    let sides = [version(&f.project, "Stage 1"), version(&f.project, "Stage 2")];
    f.compare(&sides);
    // The working copy stands on Stage 2.
    assert_eq!(f.cells("Boost"), [differs(2, 20.0), Across::Same]);
    assert_eq!(f.cells("Fuel"), [differs(1, 3.0), Across::Same]);
}

#[test]
fn another_project_reads_through_its_own_definitions() {
    let mut f = fixture();
    let dir = f.dir.path().to_owned();
    let same = other_project(&dir, "same", &f.pack, |_| {});
    let wider = other_project(&dir, "wider", &f.pack, |pack| {
        pack.maps[0].columns = 8;
        pack.maps.remove(1);
    });
    // A map of its own with the same name is not the same map.
    let unrelated = other_project(&dir, "unrelated", &f.pack, |pack| {
        for m in &mut pack.maps {
            m.map_id = le_core::maps::new_id();
        }
    });
    f.compare(&[same, wider, unrelated]);
    assert_eq!(f.cells("Boost"), [Across::Same, Across::OtherSize { columns: 8, rows: 4 }, Across::Missing]);
    assert_eq!(f.cells("Fuel"), [differs(1, 3.0), Across::Missing, Across::Missing]);
}

#[test]
fn an_id_used_once_on_each_side_matches_across_packs_and_a_repeated_one_does_not() {
    let mut f = fixture();
    let dir = f.dir.path().to_owned();
    let repacked = other_project(&dir, "repacked", &f.pack, |pack| pack.pack_id = le_core::maps::new_id());
    f.compare(std::slice::from_ref(&repacked));
    assert_eq!(f.cells("Boost"), [Across::Same]);

    let first = |maps: Vec<MapDef>, pack: &str| SideData {
        title: pack.into(),
        packs: Arc::new(vec![pack.to_owned(); maps.len()]),
        maps: Arc::new(maps),
        bytes: Arc::new(vec![0; 16]),
        element: "e".into(),
    };
    let map = MapDef::new("m", "e", 0, 1, 1, DataMode::U8);
    let twice = first(vec![map.clone(), map.clone()], "a");
    let report = compute(vec![twice, first(vec![map], "b")], &AtomicUsize::new(0), &AtomicBool::new(false)).unwrap();
    assert!(report.rows.iter().all(|r| r.cells == [Across::Missing]));
}

#[test]
fn a_memory_is_picked_by_id_then_name_then_as_the_only_one() {
    let two = [("1", "Flash"), ("2", "EEPROM")];
    assert_eq!(pick_memory(two.into_iter(), "2", "Flash"), Some(1));
    assert_eq!(pick_memory(two.into_iter(), "9", "EEPROM"), Some(1));
    assert_eq!(pick_memory(two.into_iter(), "9", "RAM"), None);
    assert_eq!(pick_memory([("1", "Flash")].into_iter(), "9", "RAM"), Some(0));
}

#[test]
fn fewer_than_two_and_more_than_eight_sides_are_refused_in_words() {
    assert_eq!(refusal(0), Some("Choose at least two sides to compare."));
    assert_eq!(refusal(1), Some("Choose at least two sides to compare."));
    assert_eq!(refusal(2), None);
    assert_eq!(refusal(8), None);
    assert_eq!(refusal(9), Some("Choose up to eight sides."));
    let mut f = fixture();
    f.compare(&[]);
    assert_eq!(f.cm.note.as_deref(), Some("Choose at least two sides to compare."));
    assert!(f.cm.report().is_none() && f.cm.choosing);
}

#[test]
fn eight_sides_are_compared_and_a_ninth_is_not_taken() {
    let mut f = fixture();
    let dir = f.dir.path().to_owned();
    let mut sides = vec![version(&f.project, "Stage 1"), version(&f.project, "Stage 2")];
    for n in 0..5 {
        sides.push(other_project(&dir, &format!("p{n}"), &f.pack, |_| {}));
    }
    f.compare(&sides);
    assert_eq!(f.cm.report().unwrap().sides.len(), 8);
    assert_eq!(f.cells("Boost").len(), 7);
    let ninth = other_project(&dir, "ninth", &f.pack, |_| {});
    f.cm.toggle(ninth, "ninth");
    assert_eq!(f.cm.chosen.len(), 8);
    assert_eq!(f.cm.note.as_deref(), Some("Choose up to eight sides."));
}

#[test]
fn the_first_side_decides_the_rows_and_what_is_measured_against() {
    let mut f = fixture();
    let stage1 = version(&f.project, "Stage 1");
    f.cm.toggle(stage1.clone(), "Stage 1");
    f.cm.make_first(1);
    assert_eq!(f.cm.chosen[0].side, stage1);
    f.compare(&[]);
    assert_eq!(f.cells("Boost"), [differs(2, 20.0)]);
    let report = f.cm.report().unwrap();
    let boost = (0..report.rows.len()).find(|&r| report.map(r).name == "Boost").unwrap();
    let lines = detail_lines(report, boost);
    let Line::Row(_, values) = &lines[lines.len() - 4] else { panic!("{lines:?}") };
    assert_eq!(values[0], Value { text: "10 (-5)".into(), direction: Direction::Lower });
    assert_eq!(values[1], Value { text: "10 (-20)".into(), direction: Direction::Lower });
    assert_eq!(values[2], Value { text: "10".into(), direction: Direction::Same });
}

#[test]
fn the_opened_map_lists_every_side_and_says_why_one_has_no_values() {
    let mut f = fixture();
    let dir = f.dir.path().to_owned();
    let without = other_project(&dir, "without", &f.pack, |pack| {
        pack.maps.remove(0);
    });
    let stage1 = version(&f.project, "Stage 1");
    f.compare(&[stage1, without]);
    let report = f.cm.report().unwrap();
    let boost = (0..report.rows.len()).find(|&r| report.map(r).name == "Boost").unwrap();
    let lines = detail_lines(report, boost);
    let titles: Vec<&str> = lines.iter().filter_map(|l| if let Line::Side(t) = l { Some(t.as_str()) } else { None }).collect();
    assert_eq!(titles, ["Working copy  (first)", "side 2  ·  2 cells · max 20", "side 3  ·  not present"]);
    // Two sides with a heading line and four rows each.
    assert_eq!(lines.len(), 3 + 2 * 5);
    let Line::Row(_, values) = &lines[8] else { panic!("{lines:?}") };
    assert_eq!(values[1], Value { text: "30 (+20)".into(), direction: Direction::Higher });
}

#[test]
fn cells_read_in_plain_words() {
    assert_eq!(cell_text(&Across::Same, "kPa"), "same");
    assert_eq!(cell_text(&differs(1, 2.5), "kPa"), "1 cell · max 2.500 kPa");
    assert_eq!(cell_text(&differs(12, 40.0), ""), "12 cells · max 40");
    assert_eq!(cell_text(&Across::Differs { cells: 0, axes: true, max_delta: None }, ""), "axes");
    assert_eq!(cell_text(&Across::Differs { cells: 2, axes: true, max_delta: Some(1.0) }, ""), "2 cells · max 1 + axes");
    assert_eq!(cell_text(&Across::Missing, ""), "not present");
    assert_eq!(cell_text(&Across::OtherSize { columns: 8, rows: 2 }, ""), "cannot compare: 8×2");
    let why = Across::Incomparable("incompatible units".into());
    assert_eq!(cell_text(&why, ""), "cannot compare");
    assert_eq!(cell_tip(&why).as_deref(), Some("incompatible units"));
    assert_eq!(cell_tip(&Across::Same), None);
}

#[test]
fn the_table_filters_searches_and_sorts_by_any_column() {
    let mut f = fixture();
    let dir = f.dir.path().to_owned();
    let without_fuel = other_project(&dir, "nofuel", &f.pack, |pack| {
        pack.maps.remove(1);
    });
    let stage2 = version(&f.project, "Stage 2");
    f.compare(&[stage2, without_fuel]);
    let report = f.cm.report().unwrap();
    let names = |only, search: &str, sort, descending| -> Vec<String> {
        shown_rows(report, only, search, sort, descending).into_iter().map(|r| report.map(r).name.clone()).collect()
    };
    assert_eq!(names(false, "", SortBy::Name, false), ["Boost", "Fuel"]);
    assert_eq!(names(false, "", SortBy::Name, true), ["Fuel", "Boost"]);
    assert_eq!(names(true, "", SortBy::Name, false), ["Fuel"]);
    assert_eq!(names(false, " BOO ", SortBy::Name, false), ["Boost"]);
    let id = f.pack.maps[1].map_id.clone();
    assert_eq!(names(false, &id, SortBy::Name, false), ["Fuel"]);
    assert_eq!(names(false, "nothing", SortBy::Name, false), Vec::<String>::new());
    // Both the same on the second side; not present sorts after same on the third.
    assert_eq!(names(false, "", SortBy::Side(2), false), ["Boost", "Fuel"]);
    assert_eq!(names(false, "", SortBy::Side(2), true), ["Fuel", "Boost"]);
    let by_id = if f.pack.maps[0].map_id < id { ["Boost", "Fuel"] } else { ["Fuel", "Boost"] };
    assert_eq!(names(false, "", SortBy::Id, false), by_id);
}

#[test]
fn a_heading_clicked_again_turns_the_order_round() {
    let mut cm = CompareMany::default();
    cm.sort_by(SortBy::Side(1));
    assert_eq!((cm.sort, cm.descending), (SortBy::Side(1), false));
    cm.sort_by(SortBy::Side(1));
    assert!(cm.descending);
    cm.sort_by(SortBy::Id);
    assert_eq!((cm.sort, cm.descending), (SortBy::Id, false));
}

#[test]
fn the_result_is_kept_until_a_side_changes() {
    let mut f = fixture();
    let stage1 = version(&f.project, "Stage 1");
    f.compare(std::slice::from_ref(&stage1));
    let shown = f.cm.shown();
    let kept = f.cm.version;
    f.cm.poll(&f.project, &f.grid, &f.ctx);
    assert!(f.cm.job.is_none() && Arc::ptr_eq(&shown, &f.cm.shown()));
    // An edit of the working copy, which is a side.
    f.grid.image.write(0x100, &[99]);
    f.cm.poll(&f.project, &f.grid, &f.ctx);
    f.cm.wait();
    assert_eq!(f.cm.version, kept + 1);
    assert_eq!(f.cells("Boost"), [differs(2, 84.0)]);

    // With saved versions only, an edit changes nothing.
    let stage2 = version(&f.project, "Stage 2");
    f.cm.toggle(SideRef::Working, "");
    f.cm.toggle(stage2, "Stage 2");
    f.compare(&[]);
    f.grid.image.write(0x100, &[55]);
    f.cm.poll(&f.project, &f.grid, &f.ctx);
    assert!(f.cm.job.is_none());
}

#[test]
fn a_project_without_the_memory_or_gone_from_disk_is_said_and_not_retried() {
    let mut f = fixture();
    let gone = SideRef::Other { root: f.dir.path().join("gone.ltproj"), version: "v".into() };
    f.compare(&[gone]);
    assert!(f.cm.note.as_deref().unwrap().starts_with("Could not read side 2:"), "{:?}", f.cm.note);
    assert!(f.cm.choosing && f.cm.report().is_none());
    f.cm.poll(&f.project, &f.grid, &f.ctx);
    assert!(f.cm.job.is_none());
}

#[test]
fn another_project_starts_a_new_choice_and_the_same_one_keeps_it() {
    let mut f = fixture();
    let stage1 = version(&f.project, "Stage 1");
    f.cm.toggle(stage1, "Stage 1");
    f.cm.open(&f.project, None, None);
    assert_eq!(f.cm.chosen.len(), 2);
    let other = Project::create(&f.dir.path().join("next.ltproj"), "next", vec![0; 16]).unwrap();
    f.cm.open(&other, None, None);
    assert_eq!(f.cm.chosen, [Chosen { side: SideRef::Working, title: "Working copy".into() }]);
}

struct Window {
    f: Fixture,
    effects: Vec<Effect>,
}

fn window() -> Harness<'static, Window> {
    let mut h = crate::test_harness().with_size(egui::vec2(1100.0, 800.0)).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, w: &mut Window| {
            let effect = w.f.cm.show(ui.ctx(), &w.f.project, &w.f.grid, [egui::Color32::RED, egui::Color32::BLUE]);
            w.effects.extend(effect);
        },
        Window { f: fixture(), effects: Vec::new() },
    );
    h.run_steps(3);
    h
}

#[test]
fn the_window_chooses_sides_lists_the_maps_and_opens_the_ordinary_compare() {
    let mut h = window();
    h.get_by_label("Compare").click();
    h.run_steps(3);
    h.get_by_label("Choose at least two sides to compare.");
    h.get_by_label("Stage 1").click();
    h.run_steps(3);
    h.get_by_label("Compare").click();
    h.run_steps(2);
    h.state_mut().f.cm.wait();
    h.run_steps(3);
    h.get_by_label("Boost");
    h.get_by_label("2 cells · max 20");
    h.get_by_label("Only maps that differ somewhere").click();
    h.run_steps(3);
    h.get_by_label_contains("2 of 2 maps");
    // The pair button carries the side's name, as the column heading does.
    let button = h.get_all_by_role_and_label(egui::accesskit::Role::Button, "Stage 1").next().unwrap();
    button.click();
    h.run_steps(3);
    let element = h.state().f.project.active_element().element_id.clone();
    let stage1 = version(&h.state().f.project, "Stage 1");
    assert_eq!(h.state().effects, [Effect::Compare(stage1, element)]);
    h.state_mut().f.cm.open_map(0);
    h.run_steps(3);
    h.get_by_label("Boost · 4×4");
}

#[test]
fn the_command_opens_the_window_and_a_side_opens_in_the_ordinary_compare() {
    let dir = tempfile::tempdir().unwrap();
    let (project, _) = this_project(dir.path());
    let stage1 = version(&project, "Stage 1");
    let root = project.root().to_owned();
    drop(project);
    let ctx = egui::Context::default();
    let mut app: EditorWindow = crate::tests::app(&ctx);
    assert!(app.load_project(crate::ProjectTarget::Open(root)));
    assert!(crate::chrome::Availability::of(&app).allows(&crate::chrome::Cmd::CompareSeveral));
    app.run(&ctx, crate::chrome::Cmd::CompareSeveral);
    assert!(app.compare_many.open);
    assert_eq!(app.compare_many.chosen.len(), 1);
    let element = app.project.as_ref().unwrap().active_element().element_id.clone();
    app.compare_with_side(stage1.clone(), &element);
    let SideRef::Version(id) = stage1 else { unreachable!() };
    assert_eq!(app.compare.this_project_version(), Some(id.as_str()));
}
