use super::*;
use crate::compare::link::{CopyWhat, Link, Pane, Tools};
use crate::grid::HexGrid;
use crate::plot::Plot2D;
use crate::tests::settled;
use crate::theme::Colours;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use le_core::DataMode;
use le_core::maps::{AxisSource, Origin, Pack};
use le_core::project::Project;
use std::path::PathBuf;

/// A comparison as the windows hold it: side A is `project` in the hex
/// view `a`, side B the project `other` in the hex view `b`.
struct State {
    link: Link,
    tools: Option<Tools>,
    a: HexGrid,
    b: HexGrid,
    plots: [Plot2D; 2],
    project: Project,
    other: Project,
    /// Side B takes writes (its project is open for writing in its window).
    b_writable: bool,
    dir: PathBuf,
    colours: Colours,
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl State {
    fn tools(&self) -> &Tools {
        self.tools.as_ref().expect("the tools are there after a frame")
    }

    fn tools_mut(&mut self) -> &mut Tools {
        self.tools.as_mut().expect("the tools are there after a frame")
    }

    /// A link command from side A's window.
    fn run(&mut self, cmd: crate::compare::link::Cmd) {
        let [pa, pb] = &mut self.plots;
        let panes = [
            Pane { grid: &mut self.a, plot: pa, writable: true, title: "donor".into(), hovered: true },
            Pane { grid: &mut self.b, plot: pb, writable: self.b_writable, title: "recipient".into(), hovered: false },
        ];
        self.link.command(0, cmd, panes, self.tools.as_ref());
    }
}

/// One frame: what the windows do around their own drawing.
fn frame(ui: &mut egui::Ui, s: &mut State) {
    let colours = s.colours;
    macro_rules! panes {
        () => {{
            let [pa, pb] = &mut s.plots;
            [
                Pane { grid: &mut s.a, plot: pa, writable: true, title: "donor".into(), hovered: true },
                Pane { grid: &mut s.b, plot: pb, writable: s.b_writable, title: "recipient".into(), hovered: false },
            ]
        }};
    }
    s.link.before(panes!(), &colours);
    if s.tools.is_none() {
        let mut tools = Tools::open(&s.link, 0, [&s.project, &s.other]);
        tools.maps.open = false;
        s.tools = Some(tools);
    }
    s.tools.as_mut().unwrap().prepare(&s.link, [&s.project, &s.other], &colours);
    let mut view = s.link.view(0, &panes!());
    view.place = crate::compare::link::Place::Stacked;
    for cmd in crate::compare::link::bar(ui, &mut view) {
        match cmd {
            crate::compare::link::Cmd::Maps => s.tools.as_mut().unwrap().maps.open = true,
            cmd => s.run(cmd),
        }
    }
    s.tools.as_mut().unwrap().show(ui.ctx());
    s.tools.as_mut().unwrap().refresh_projects(&s.link, [&s.project, &s.other]);
    let reports = s.tools.as_mut().unwrap().apply(&mut s.link, panes!());
    for r in reports {
        let result = crate::compare::common::attach_report(&mut s.other, &r.file_name, &r.text);
        s.tools.as_mut().unwrap().import.saved(result);
    }
    s.link.after(panes!());
    // As each window does: a side's edits go to its project.
    let mut maps = crate::maps_ui::MapsUi::new();
    s.a.submit_edits(Some(&mut s.project), &mut maps).unwrap();
    s.b.submit_edits(Some(&mut s.other), &mut maps).unwrap();
}

/// Bytes that look like code: no long runs, nothing repeating.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

/// What the two projects hold.
struct Setup {
    a_original: Vec<u8>,
    a_maps: Vec<MapDef>,
    /// Writes to A's working copy: the tune.
    a_writes: Vec<(usize, Vec<u8>)>,
    b_original: Vec<u8>,
    /// Writes to B's working copy, before the comparison.
    b_writes: Vec<(usize, Vec<u8>)>,
}

/// Two projects compared: side B is the recipient's working copy.
fn harness(setup: Setup) -> Harness<'static, State> {
    let dir = std::env::temp_dir().join(format!("lt-import-{}", le_core::maps::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let other_root = dir.join("recipient.ltproj");
    let other = {
        let mut p = Project::create(&other_root, "recipient", setup.b_original).unwrap();
        for (at, bytes) in &setup.b_writes {
            p.write(0, *at as u64, bytes).unwrap();
        }
        p
    };
    let mut project = Project::create(&dir.join("donor.ltproj"), "donor", setup.a_original).unwrap();
    let element = project.manifest().elements[0].element_id.clone();
    let mut pack = Pack::new("maps", Origin::User);
    pack.maps = setup
        .a_maps
        .into_iter()
        .map(|mut m| {
            m.element_id = element.clone();
            m
        })
        .collect();
    project.save_pack(pack).unwrap();
    for (at, bytes) in &setup.a_writes {
        project.write(0, *at as u64, bytes).unwrap();
    }
    let image = Image::with_baseline(project.original(0).unwrap().to_vec(), project.working(0).unwrap().to_vec()).unwrap();
    let grid = HexGrid::new(image);
    let b = HexGrid::new(Image::with_baseline(other.original(0).unwrap().to_vec(), other.working(0).unwrap().to_vec()).unwrap());
    let colours =
        Colours { higher: egui::Color32::from_rgb(250, 10, 10), lower: egui::Color32::from_rgb(10, 10, 250), ..Colours::default() };
    let state = State {
        link: Link::new(0, 1),
        tools: None,
        a: grid,
        b,
        plots: [Plot2D::default(), Plot2D::default()],
        project,
        other,
        b_writable: true,
        dir,
        colours,
    };
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 1000.0))
        .with_max_steps(64)
        .with_context_setup(crate::theme::apply)
        .build_ui_state(frame, state);
    settled(&mut h);
    h
}

fn command(h: &mut Harness<'static, State>, cmd: crate::compare::link::Cmd) {
    h.state_mut().run(cmd);
    settled(h);
}

/// Opening the maps view can show a spinner until the local comparison
/// finishes. Let that worker answer before requesting the fixture match.
fn match_maps(h: &mut Harness<'static, State>) {
    settled(h);
    h.state_mut().tools_mut().maps.match_fixture();
    settled(h);
}

const SHIFT: usize = 0x300;

/// A 4×2 map of bytes at `at`, its X axis the 4 bytes before it.
fn map(name: &str, at: usize) -> MapDef {
    let mut m = MapDef::new(name, "e", at as u64, 4, 2, DataMode::U8);
    m.unit = "Nm".into();
    m.x_axis.unit = "rpm".into();
    m.x_axis.source =
        AxisSource::Memory { address: at as u64 - 4, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    m
}

const M0: usize = 0x1000;
const M1: usize = 0x1100;
const M2: usize = 0x1200;
/// B's stock M0 and M1: three cells differ from A's stock (100 and 50).
/// The rest agree, as matching by bytes wants most of a map's bytes to.
const M0_B: [u8; 8] = [80, 80, 80, 100, 100, 100, 100, 100];
const M1_B: [u8; 8] = [40, 40, 40, 50, 50, 50, 50, 50];
/// M0 as a difference: B's stock + 10. M1 as a ratio: B's stock × 60/50.
const M0_AFTER: [u8; 8] = [90, 90, 90, 110, 110, 110, 110, 110];
const M1_AFTER: [u8; 8] = [48, 48, 48, 60, 60, 60, 60, 60];

/// A: three maps; M0 100 → 110, M1 50 → 60, M2 noise with its first cell
/// changed. B: A's file 0x300 bytes on, its stock M0 and M1 a little different.
fn donor_job() -> Setup {
    let mut a = noise(0x4000, 1);
    a[M0..M0 + 8].fill(100);
    a[M1..M1 + 8].fill(50);
    let mut b = noise(SHIFT, 2);
    b.extend_from_slice(&a);
    b[M0 + SHIFT..M0 + SHIFT + 8].copy_from_slice(&M0_B);
    b[M1 + SHIFT..M1 + SHIFT + 8].copy_from_slice(&M1_B);
    let m2_first = a[M2].wrapping_add(7);
    Setup {
        a_original: a,
        a_maps: vec![map("M0", M0), map("M1", M1), map("M2", M2)],
        a_writes: vec![(M0, vec![110; 8]), (M1, vec![60; 8]), (M2, vec![m2_first])],
        b_original: b,
        b_writes: Vec::new(),
    }
}

/// Open the maps view, tick these maps, send them, close the maps view.
fn send(h: &mut Harness<'static, State>, names: &[&str]) {
    h.get_by_label("Maps…").click();
    match_maps(h);
    assert!(h.state().tools().maps.open, "the Maps button opens the maps view");
    for n in names {
        h.get_by_label(&format!("Tick {n}")).click();
        h.run();
    }
    h.get_by_label_contains("Send to Import changes").click();
    h.run();
    h.run();
    let s = h.state_mut();
    let note = s.tools().maps.note.clone().unwrap();
    assert!(note.contains("sent to Import changes"), "{note}");
    s.tools_mut().maps.open = false;
    h.run();
    h.run();
}

fn b_bytes(h: &Harness<'static, State>, at: usize, n: usize) -> Vec<u8> {
    h.state().b.image.data()[at..at + n].to_vec()
}

fn b_saved(h: &Harness<'static, State>, at: usize, n: usize) -> Vec<u8> {
    h.state().other.working(0).unwrap()[at..at + n].to_vec()
}

#[cfg(feature = "render-tests")]
#[test]
fn render_compare_dialogs() {
    let Some(out) = std::env::var_os("LT_RENDER_DIR").map(std::path::PathBuf::from) else { return };
    let mut h = harness(donor_job());
    command(&mut h, crate::compare::link::Cmd::Offset(SHIFT as i64));
    match_maps(&mut h);
    send(&mut h, &["M0", "M1"]);
    h.render().unwrap().save(out.join("import-changes.png")).unwrap();
    h.state_mut().tools_mut().import.open = false;
    h.state_mut().tools_mut().maps.open = true;
    settled(&mut h);
    h.run();
    h.render().unwrap().save(out.join("compare-maps.png")).unwrap();
}

#[test]
fn assistant_requires_explicit_conversion_and_blocks_temperature_ratios_even_in_bulk() {
    let mut h = harness(donor_job());
    command(&mut h, crate::compare::link::Cmd::Offset(SHIFT as i64));
    match_maps(&mut h);
    send(&mut h, &["M0"]);
    let mut pair = h.state().tools().import.items[0].map.clone();
    pair.a_map.unit = "°C".into();
    pair.b_map.as_mut().unwrap().unit = "°F".into();
    h.state_mut().tools_mut().import.start(vec![pair.clone()]);
    h.run();
    h.run();
    assert!(h.state_mut().tools_mut().import.built().unwrap().plan.proposal.is_empty());
    h.get_by_label("Convert to B’s units").click_accesskit();
    h.run();
    h.run();
    let import = &mut h.state_mut().tools_mut().import;
    let b = import.built().unwrap();
    assert_eq!(b.checks[0].stock_differs, Some(8));
    assert_eq!(b.plan.proposal.patches[0].after[0], 98, "B gets the change of 18 °F");
    import.set_all_modes(Mode::Percent);
    let b = import.built().unwrap();
    assert!(matches!(&b.checks[0].transfer, Err(SkipReason::NotRatioScale(_))));
    assert!(b.plan.proposal.is_empty());
    import.start(vec![pair]);
    assert!(!import.items[0].units_reviewed, "review is scoped to the current selection");
}

#[test]
fn ticked_maps_reach_the_assistant_and_difference_and_ratio_land_at_the_offset_as_one_undo_step() {
    let mut h = harness(donor_job());
    command(&mut h, crate::compare::link::Cmd::Offset(SHIFT as i64));
    match_maps(&mut h);
    send(&mut h, &["M0", "M1"]);
    {
        let ic = &h.state().tools().import;
        assert!(ic.open, "the assistant opened");
        let names: Vec<&str> = ic.items.iter().map(|i| i.map.a_map.name.as_str()).collect();
        assert_eq!(names, ["M0", "M1"], "the ticked maps reached it");
        assert!(ic.items.iter().all(|i| i.mode == Mode::Difference), "Difference by default");
    }
    // Where each goes: found by bytes at the offset.
    assert!(h.query_by_label_contains(&format!("{:X}h", M0 + SHIFT)).is_some());
    assert!(h.query_by_label_contains(&format!("{:X}h", M1 + SHIFT)).is_some());
    // M0 as a difference, M1 as a ratio.
    h.get_by_label("All: Ratio").click();
    h.run();
    h.state_mut().tools_mut().import.set_mode(0, Mode::Difference);
    h.run();
    {
        let s = h.state_mut();
        let b = s.tools_mut().import.built().unwrap();
        assert!(b.checks.iter().all(|c| c.conflicts.is_empty()), "{:?}", b.checks.iter().map(|c| &c.conflicts).collect::<Vec<_>>());
        assert_eq!(b.plan.planned.len(), 2);
        assert!(b.plan.skipped.is_empty());
        // The preview: B's bytes before and after.
        let patches = &b.plan.proposal.patches;
        assert_eq!(patches.len(), 2);
        assert_eq!(
            (patches[0].offset, patches[0].before.clone(), patches[0].after.clone()),
            (M0 + SHIFT, M0_B.to_vec(), M0_AFTER.to_vec())
        );
        assert_eq!(
            (patches[1].offset, patches[1].before.clone(), patches[1].after.clone()),
            (M1 + SHIFT, M1_B.to_vec(), M1_AFTER.to_vec())
        );
    }
    assert!(h.query_by_label_contains("Preview: B before and after (2 byte runs)").is_some());
    let steps = h.state().b.changes.len();
    h.get_by_label("Apply to B").click_accesskit();
    h.run();
    h.run();
    {
        let s = h.state();
        assert!(s.tools().import.refused.is_none(), "{:?}", s.tools().import.refused);
        assert_eq!(s.b.changes.len(), steps + 1, "one undo step on B");
    }
    // 80 + (110 − 100) = 90; 40 × 60 / 50 = 48. At the offset, in B's view and B's project.
    assert_eq!(b_bytes(&h, M0 + SHIFT, 8), M0_AFTER.to_vec());
    assert_eq!(b_bytes(&h, M1 + SHIFT, 8), M1_AFTER.to_vec());
    assert_eq!(b_saved(&h, M0 + SHIFT, 8), M0_AFTER.to_vec());
    assert_eq!(b_saved(&h, M1 + SHIFT, 8), M1_AFTER.to_vec());
    // Nothing else of B moved, and A is as it was.
    assert_eq!(h.state().a.changes.len(), 0);
    let label = h.state().b.changes.undo_label().unwrap_or_default().to_string();
    assert!(label.contains("import changes from donor") && label.contains("difference") && label.contains("percent"), "{label}");
    // One undo takes both maps back.
    {
        let s = h.state_mut();
        s.b.undo();
    }
    h.run();
    assert_eq!(b_bytes(&h, M0 + SHIFT, 8), M0_B.to_vec());
    assert_eq!(b_bytes(&h, M1 + SHIFT, 8), M1_B.to_vec());
    assert_eq!(b_saved(&h, M1 + SHIFT, 8), M1_B.to_vec());
}

#[test]
fn a_conflict_is_shown_and_the_map_can_be_skipped_and_the_report_is_saved() {
    let mut setup = donor_job();
    // B's working copy already has its own change in M1.
    setup.b_writes.push((M1 + SHIFT, vec![41, 42]));
    // A's map list names a checksum over M2's first cells.
    let mut sum = MapDef::new("Checksum CRC", "e", M2 as u64, 2, 1, DataMode::U8);
    sum.folder = "System".into();
    setup.a_maps.push(sum);
    let mut h = harness(setup);
    command(&mut h, crate::compare::link::Cmd::Offset(SHIFT as i64));
    match_maps(&mut h);
    send(&mut h, &["M0", "M1", "M2"]);
    // The conflicts are shown.
    assert!(h.query_by_label_contains("B already differs from its reference in 2 cells").is_some());
    assert!(h.query_by_label_contains("checksum storage (Checksum CRC").is_some());
    {
        let s = h.state_mut();
        let b = s.tools_mut().import.built().unwrap();
        assert_eq!(b.checks[1].conflicts, vec![Conflict::RecipientChanged(2)]);
        assert!(matches!(&b.checks[2].conflicts[..], [Conflict::Excluded { .. }]), "{:?}", b.checks[2].conflicts);
        let items = &s.tools().import.items;
        assert!(!items[1].skip, "a map B changed is shown, not skipped by itself");
        assert!(items[2].skip, "a map over checksum storage is skipped by default");
    }
    // Skip M1 too.
    h.get_by_label("Skip M1").click();
    h.run();
    assert!(h.state().tools().import.items[1].skip);
    let m1_before = b_bytes(&h, M1 + SHIFT, 8);
    let m2_before = b_bytes(&h, M2 + SHIFT, 8);
    h.get_by_label("Apply to B").click_accesskit();
    h.run();
    h.run();
    assert_eq!(b_bytes(&h, M0 + SHIFT, 8), M0_AFTER.to_vec(), "M0 is written");
    assert_eq!(b_bytes(&h, M1 + SHIFT, 8), m1_before, "M1 was skipped");
    assert_eq!(b_bytes(&h, M2 + SHIFT, 8), m2_before, "M2 was skipped");
    // The report: what was written and skipped, saved into B's project.
    let text = h.state().tools().import.report.as_ref().expect("a report").text.clone();
    assert!(text.contains("Written (1):\n- M0 -> B 1300h"), "{text}");
    assert!(text.contains("- M1: skipped by the user (B already differs from its reference in 2 cells"), "{text}");
    assert!(text.contains("- M2: skipped by the user (writes"), "{text}");
    assert!(text.contains("Donor original: donor · Original"), "{text}");
    assert!(text.contains("SHA-256"));
    h.get_by_label("Save report to B's project").click_accesskit();
    h.run();
    h.run();
    let s = h.state();
    assert!(s.tools().import.refused.is_none(), "{:?}", s.tools().import.refused);
    let p = &s.other;
    let linked = p.attachments().unwrap();
    assert_eq!(linked.len(), 1);
    assert!(linked[0].file_name.starts_with("Import changes ") && linked[0].file_name.ends_with(".txt"));
    assert_eq!(std::fs::read_to_string(p.attachment_path(&linked[0]).unwrap()).unwrap(), text);
    assert_eq!(s.tools().import.report.as_ref().unwrap().saved.as_deref(), Some(linked[0].relative_path().unwrap().as_str()));
}

#[test]
fn applying_to_a_read_only_side_is_refused() {
    let mut h = harness(donor_job());
    h.state_mut().b_writable = false;
    command(&mut h, crate::compare::link::Cmd::Offset(SHIFT as i64));
    match_maps(&mut h);
    send(&mut h, &["M0"]);
    let before = b_bytes(&h, M0 + SHIFT, 8);
    h.get_by_label("Apply to B").click_accesskit();
    h.run();
    h.run();
    {
        let s = h.state();
        assert!(s.tools().import.refused.as_deref().unwrap().contains("read-only"), "{:?}", s.tools().import.refused);
        assert!(s.b.changes.is_empty());
    }
    assert_eq!(b_bytes(&h, M0 + SHIFT, 8), before, "nothing was written");
    // Only change write access. match_maps() would request a fresh match,
    // which requires sending the newly reviewed pairs to Import again.
    h.state_mut().b_writable = true;
    h.run();
    h.run();
    h.get_by_label("Apply to B").click_accesskit();
    h.run();
    h.run();
    assert_eq!(b_bytes(&h, M0 + SHIFT, 8), M0_AFTER.to_vec());
    assert_eq!(h.state().b.changes.len(), 1);
}

#[test]
fn the_workspace_offset_and_colours_reach_the_maps_view_and_its_offset_comes_back() {
    let mut h = harness(donor_job());
    command(&mut h, crate::compare::link::Cmd::Offset(SHIFT as i64));
    {
        let s = h.state();
        let cm = &s.tools().maps;
        assert_eq!(cm.alignment().offset, SHIFT as i64, "the connect bar's offset reached the maps view");
        assert_eq!(cm.higher, s.colours.higher, "the user's higher colour");
        assert_eq!(cm.lower, s.colours.lower, "the user's lower colour");
    }
    match_maps(&mut h);
    let row = h.state().tools().maps.rows().iter().find(|r| r.row.a == 0).cloned().unwrap();
    assert_eq!(row.row.b.unwrap().address as usize, M0 + SHIFT, "matched at the workspace's offset");
    // The ribbon's Compare maps opens the view.
    h.state_mut().tools_mut().maps.open = true;
    settled(&mut h);
    assert!(h.state().tools().maps.open);
    // An offset typed in the maps view comes back to the workspace.
    h.get_by_label("Offset of B (hex)").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_label("Offset of B (hex)").type_text("310");
    h.run();
    h.key_press(egui::Key::Enter);
    settled(&mut h);
    assert_eq!(h.state().link.offset, 0x310, "the maps view's offset is the workspace's now");
}

#[test]
fn copy_a_to_b_takes_the_map_under_the_cursor() {
    let mut setup = donor_job();
    // B's stock M0 is A's; A changed M0's cells 0–2 and 5–7, not 3 and 4.
    let b = &mut setup.b_original;
    b[M0 + SHIFT..M0 + SHIFT + 8].fill(100);
    setup.a_writes[0] = (M0, vec![110, 111, 112, 100, 100, 115, 116, 117]);
    let mut h = harness(setup);
    command(&mut h, crate::compare::link::Cmd::Offset(SHIFT as i64));
    match_maps(&mut h);
    // The cursor on M0's last cell, nothing selected: the whole map is copied,
    // not just the run of differences under the cursor.
    h.state_mut().a.move_cursor(M0 as i64 + 6, false);
    h.run();
    assert_eq!(h.state().tools().map_under(0, M0 + 6, 1), Some((M0..M0 + 8, SHIFT as i64, "M0".to_string())));
    command(&mut h, crate::compare::link::Cmd::Copy(CopyWhat::Auto, 1));
    {
        let s = h.state();
        assert!(s.link.note.as_deref().unwrap().contains("map M0"), "{:?}", s.link.note);
        assert_eq!(s.b.changes.len(), 1, "one undo step");
    }
    assert_eq!(b_bytes(&h, M0 + SHIFT, 8), vec![110, 111, 112, 100, 100, 115, 116, 117]);
    assert_eq!(b_saved(&h, M0 + SHIFT, 8), vec![110, 111, 112, 100, 100, 115, 116, 117]);
    // The maps are listed again off the UI thread once B has changed.
    h.state_mut().tools_mut().maps.wait();
    h.run();
    // Outside any map, the run of differences under the cursor is copied as before.
    h.state_mut().a.move_cursor(M2 as i64, false);
    h.run();
    command(&mut h, crate::compare::link::Cmd::Copy(CopyWhat::Auto, 1));
    let a_m2 = h.state().a.image.data()[M2];
    assert_eq!(b_bytes(&h, M2 + SHIFT, 1), vec![a_m2], "M2's changed cell (M2 itself is a map too)");
    h.state_mut().tools_mut().maps.wait();
    h.run();
    // A selection still wins over the map.
    {
        let s = h.state_mut();
        s.a.move_cursor(M1 as i64, false);
        s.a.move_cursor(M1 as i64 + 1, true);
    }
    h.run();
    command(&mut h, crate::compare::link::Cmd::Copy(CopyWhat::Auto, 1));
    assert_eq!(b_bytes(&h, M1 + SHIFT, 8), vec![60, 60, 40, 50, 50, 50, 50, 50]);
}

/// The files these tests read are your own: each is named by an environment
/// variable, and the test skips when it is not set (nothing private is in the
/// repository). Here, a Volvo ME7 file and its converted LTDef map list.
const PRIVATE_DATA: &str = "set LLANDOWEDITOR_TEST_ME7_BIN and LLANDOWEDITOR_TEST_ME7_LTDEF to run it";

fn private_file(var: &str) -> std::io::Result<Vec<u8>> {
    std::fs::read(std::env::var_os(var).ok_or_else(|| std::io::Error::other(format!("{var} is not set")))?)
}
const REAL_SHIFT: usize = 0x800;

/// The real pair: the Volvo ME7 file with its WinOLS map list as side A,
/// three maps tuned; side B the same file 0x800 bytes on, its stock values
/// in those maps a little different, and no maps of its own.
#[test]
fn real_file_tune_carried_over_to_a_shifted_recipient() {
    let Ok(bin) = private_file("LLANDOWEDITOR_TEST_ME7_BIN") else {
        eprintln!("skipped: {PRIVATE_DATA}");
        return;
    };
    let Ok(csv) = private_file("LLANDOWEDITOR_TEST_ME7_LTDEF") else {
        eprintln!("skipped: {PRIVATE_DATA}");
        return;
    };
    let imported = le_core::ltdef::read(
        &csv,
        &[le_core::ltdef::ElementInfo {
            element_id: ("e").to_string(),
            name: "".into(),
            length: bin.len() as u64,
            sha256: le_core::project::fsio::sha256_hex(&bin),
        }],
        Some(&bin),
    )
    .unwrap()
    .imported;
    let maps = imported.pack.maps.clone();
    let low = |m: &MapDef, r: usize, c: usize| {
        let at = m.cell_offset(r, c);
        if m.storage.is_hilo() { at + m.storage.width() - 1 } else { at }
    };
    let cells = |m: &MapDef| (0..m.rows as usize).flat_map(move |r| (0..m.columns as usize).map(move |c| (r, c))).collect::<Vec<_>>();
    // Plain maps with an axis of their own in memory, every low byte small
    // enough to take +3, and no zero values (for the ratio).
    let fits = |m: &MapDef| {
        m.bits.is_none()
            && m.cells() >= 8
            && m.cell_stride == 0
            && m.row_stride == 0
            && !m.storage.is_float()
            && m.factor > 0.0
            && [AxisDir::X, AxisDir::Y].iter().any(|&d| matches!(m.axis(d).source, AxisSource::Memory { .. }) && m.axis_len(d) >= 4)
            && cells(m).iter().all(|&(r, c)| bin[low(m, r, c)] < 0xF0 && bin[low(m, r, c)] > 0)
            && !maps.iter().any(|o| o.map_id != m.map_id && le_core::maps::overlap(o, m).is_some())
    };
    let tuned: Vec<usize> = (0..maps.len()).filter(|&i| fits(&maps[i])).step_by(7).take(3).collect();
    assert_eq!(tuned.len(), 3, "three maps to tune");
    // A: every cell's low byte + 1. B's stock: every third cell + 2 (matching by
    // bytes wants most of a map's bytes to agree).
    let mut a_writes = Vec::new();
    let mut b = noise(REAL_SHIFT, 9);
    b.extend_from_slice(&bin);
    for &i in &tuned {
        for (k, (r, c)) in cells(&maps[i]).into_iter().enumerate() {
            let at = low(&maps[i], r, c);
            a_writes.push((at, vec![bin[at] + 1]));
            b[at + REAL_SHIFT] = bin[at] + if k % 3 == 0 { 2 } else { 0 };
        }
    }
    let setup = Setup { a_original: bin.clone(), a_maps: maps.clone(), a_writes, b_original: b.clone(), b_writes: Vec::new() };
    let mut h = harness(setup);
    command(&mut h, crate::compare::link::Cmd::Offset(REAL_SHIFT as i64));
    match_maps(&mut h);
    // Tick the three maps and send them, as the maps view does.
    {
        let s = h.state_mut();
        let cm = &mut s.tools_mut().maps;
        let a_maps = cm.sides().a.maps.clone();
        let index = |m: &MapDef| a_maps.iter().position(|x| x.name == m.name && x.address == m.address).unwrap();
        for &i in &tuned {
            let row = cm.rows().iter().find(|r| r.row.a == index(&maps[i])).unwrap().clone();
            assert!(row.comparable(), "{} found in B with the same structure ({:?})", maps[i].name, row.row.how);
            assert_eq!(row.row.b.unwrap().address, maps[i].address + REAL_SHIFT as u64, "{} at the offset", maps[i].name);
            cm.set_ticked(index(&maps[i]), true);
        }
        cm.send_to_import();
    }
    h.run();
    h.run();
    // The first two as a difference, the third as a ratio.
    {
        let s = h.state_mut();
        assert_eq!(s.tools().import.items.len(), 3);
        s.tools_mut().import.set_mode(2, Mode::Percent);
        let built = s.tools_mut().import.built().unwrap();
        assert_eq!(built.plan.planned.len(), 3, "{:?}", built.plan.skipped);
        assert!(built.checks.iter().all(|c| c.conflicts.is_empty()), "{:?}", built.checks.iter().map(|c| &c.conflicts).collect::<Vec<_>>());
    }
    h.get_by_label("Apply to B").click_accesskit();
    h.run();
    h.run();
    assert_eq!(h.state().b.changes.len(), 1, "one undo step on B");
    let after = Image::new(h.state().b.image.data().to_vec());
    let b_stock = Image::new(b);
    let a_orig = Image::new(bin.clone());
    let a_tuned = Image::new(h.state().a.image.data().to_vec());
    for (k, &i) in tuned.iter().enumerate() {
        let m = &maps[i];
        let bm = compare::moved(m, REAL_SHIFT as i64).unwrap();
        for (j, (r, c)) in cells(m).into_iter().enumerate() {
            let at = low(m, r, c);
            if k < 2 {
                // B's stock + A's change: the low byte is the original + 1, + 2 more where B's stock differs.
                assert_eq!(after.data()[at + REAL_SHIFT], bin[at] + if j % 3 == 0 { 3 } else { 1 }, "{} cell {r},{c}", m.name);
            } else {
                let want = transfer::transfer_value(
                    Mode::Percent,
                    m.value_at(&a_orig, r, c).unwrap(),
                    m.value_at(&a_tuned, r, c).unwrap(),
                    bm.value_at(&b_stock, r, c).unwrap(),
                )
                .unwrap();
                let got = bm.value_at(&after, r, c).unwrap();
                assert!((got - want).abs() <= m.factor.abs() * 0.5 + 1e-9, "{} cell {r},{c}: {got} for {want}", m.name);
            }
        }
    }
    // Only the three maps' bytes of B changed.
    let changed: usize = after.data().iter().zip(b_stock.data()).filter(|(x, y)| x != y).count();
    let expected: usize = tuned.iter().map(|&i| maps[i].cells()).sum();
    assert!(changed <= expected, "{changed} bytes changed for {expected} cells");
    assert!(h.state().tools().import.report.as_ref().unwrap().text.contains("Written (3):"));
}

/// The real pair again, with B's stock values different in every byte of
/// the tuned map (another calibration): by bytes cannot place it, its
/// axis does, and the assistant says so before writing A's change.
#[test]
fn real_file_map_with_other_stock_values_found_by_axis() {
    let Ok(bin) = private_file("LLANDOWEDITOR_TEST_ME7_BIN") else {
        eprintln!("skipped: {PRIVATE_DATA}");
        return;
    };
    let Ok(csv) = private_file("LLANDOWEDITOR_TEST_ME7_LTDEF") else {
        eprintln!("skipped: {PRIVATE_DATA}");
        return;
    };
    let imported = le_core::ltdef::read(
        &csv,
        &[le_core::ltdef::ElementInfo {
            element_id: ("e").to_string(),
            name: "".into(),
            length: bin.len() as u64,
            sha256: le_core::project::fsio::sha256_hex(&bin),
        }],
        Some(&bin),
    )
    .unwrap()
    .imported;
    let maps = imported.pack.maps.clone();
    let cells = |m: &MapDef| (0..m.rows as usize).flat_map(move |r| (0..m.columns as usize).map(move |c| (r, c))).collect::<Vec<_>>();
    let bytes_of = |m: &MapDef| {
        cells(m)
            .into_iter()
            .flat_map(|(r, c)| {
                let at = m.cell_offset(r, c);
                at..at + m.storage.width()
            })
            .collect::<Vec<_>>()
    };
    let low = |m: &MapDef, r: usize, c: usize| {
        let at = m.cell_offset(r, c);
        if m.storage.is_hilo() { at + m.storage.width() - 1 } else { at }
    };
    let fits = |m: &MapDef| {
        m.bits.is_none()
            && m.cells() >= 8
            && m.cell_stride == 0
            && m.row_stride == 0
            && !m.storage.is_float()
            && m.factor > 0.0
            && [AxisDir::X, AxisDir::Y].iter().any(|&d| matches!(m.axis(d).source, AxisSource::Memory { .. }) && m.axis_len(d) >= 4)
            && bytes_of(m).iter().all(|&at| bin[at] < 0xF0)
            && !maps.iter().any(|o| o.map_id != m.map_id && le_core::maps::overlap(o, m).is_some())
    };
    let i = (0..maps.len()).find(|&i| fits(&maps[i])).expect("a map to tune");
    let m = maps[i].clone();
    // A: every cell + 1 (low byte). B: the file 0x800 on, every byte of this
    // map + 2, so none of its bytes agree with A's reference.
    let a_writes: Vec<(usize, Vec<u8>)> = cells(&m)
        .into_iter()
        .map(|(r, c)| {
            let at = low(&m, r, c);
            (at, vec![bin[at] + 1])
        })
        .collect();
    let mut b = noise(REAL_SHIFT, 9);
    b.extend_from_slice(&bin);
    for at in bytes_of(&m) {
        b[at + REAL_SHIFT] = bin[at] + 2;
    }
    let setup = Setup { a_original: bin.clone(), a_maps: maps.clone(), a_writes, b_original: b.clone(), b_writes: Vec::new() };
    let mut h = harness(setup);
    command(&mut h, crate::compare::link::Cmd::Offset(REAL_SHIFT as i64));
    match_maps(&mut h);
    {
        let s = h.state_mut();
        let cm = &mut s.tools_mut().maps;
        let a_maps = cm.sides().a.maps.clone();
        let ai = a_maps.iter().position(|x| x.name == m.name && x.address == m.address).unwrap();
        let row = cm.rows().iter().find(|r| r.row.a == ai).unwrap().clone();
        assert_eq!(row.row.how, compare::How::ByAxis, "{} placed by its axis", m.name);
        assert_eq!(row.row.b.unwrap().address, m.address + REAL_SHIFT as u64);
        assert!(row.comparable());
        cm.set_ticked(ai, true);
        cm.send_to_import();
    }
    h.run();
    h.run();
    {
        let built = h.state_mut().tools_mut().import.built().unwrap();
        assert_eq!(built.plan.planned.len(), 1, "{:?}", built.plan.skipped);
        assert!(
            matches!(built.checks[0].conflicts[..], [Conflict::FoundByAxis(Some(n))] if n == m.cells()),
            "{:?}",
            built.checks[0].conflicts
        );
        assert!(built.checks[0].conflicts[0].text().starts_with("found by its axes only"));
    }
    assert!(!h.state().tools().import.items[0].skip, "a warning, not skipped");
    h.get_by_label("Apply to B").click_accesskit();
    h.run();
    h.run();
    assert_eq!(h.state().b.changes.len(), 1, "one undo step on B");
    let after = Image::new(h.state().b.image.data().to_vec());
    let b_stock = Image::new(b);
    let bm = compare::moved(&m, REAL_SHIFT as i64).unwrap();
    for (r, c) in cells(&m) {
        // B's own stock value plus A's change of one step.
        let want = bm.value_at(&b_stock, r, c).unwrap() + m.factor;
        let got = bm.value_at(&after, r, c).unwrap();
        assert!((got - want).abs() <= m.factor.abs() * 0.5 + 1e-9, "{} cell {r},{c}: {got} for {want}", m.name);
    }
}

#[test]
fn review_compare_refreshes_scaling_and_write_permissions_on_definition_only_edits() {
    let mut h = harness(donor_job());
    match_maps(&mut h);
    let s = h.state_mut();
    let mut pack = s.project.pack_list().next().unwrap().0.clone();
    let id = pack.maps[0].map_id.clone();
    pack.maps[0].read_only = true;
    pack.maps[0].factor = 2.;
    s.project.save_pack(pack).unwrap();
    match_maps(&mut h);
    let sides = h.state().tools().maps.sides();
    let m = sides.a.maps.iter().find(|m| m.map_id == id).unwrap();
    assert_eq!((m.factor, m.read_only), (2., true));
}

#[test]
fn moving_an_exclusion_rebuilds_the_preview_even_if_the_count_is_unchanged() {
    let mut h = harness(donor_job());
    command(&mut h, crate::compare::link::Cmd::Offset(SHIFT as i64));
    match_maps(&mut h);
    send(&mut h, &["M0"]);
    let import = &mut h.state_mut().tools_mut().import;
    let mut inputs = import.inputs.clone().unwrap();
    inputs.excluded = vec![Excluded { range: 0..1, why: "reserved".to_owned() }];
    import.set_inputs(inputs.clone());
    assert!(!import.built().unwrap().plan.proposal.is_empty());
    inputs.excluded[0].range = M0 + SHIFT..M0 + SHIFT + 1;
    import.set_inputs(inputs);
    assert!(import.built().unwrap().plan.proposal.is_empty());
    import.apply();
    assert!(import.effects.is_empty());
}

#[test]
fn sending_maps_again_keeps_choices_separate_for_reused_ids() {
    let first =
        TickedMap { a: 0, a_map: map("M0", M0), how: compare::How::ByName, b_map: Some(map("M0", M0 + SHIFT)), same_structure: true };
    let second = TickedMap { a: 1, ..first.clone() };
    let mut import = ImportChanges::default();
    import.start(vec![first.clone(), second.clone()]);
    import.set_mode(0, Mode::Absolute);
    import.set_skip(1, true);
    import.start(vec![second, first]);
    assert!(import.items[0].skip);
    assert_eq!(import.items[0].mode, Mode::Difference);
    assert!(!import.items[1].skip);
    assert_eq!(import.items[1].mode, Mode::Absolute);
}

#[test]
fn mixed_order_overlap_names_the_other_map_even_after_a_skipped_row() {
    let pair = |a: usize, name: &str, storage, offset| {
        let mut m = MapDef::new(name, "e", 2 * a as u64, 1, 1, storage);
        m.unit = "Nm".into();
        m.bits = Some(le_core::maps::BitField { offset, width: 4 });
        let mut b = m.clone();
        b.address = 0;
        TickedMap { a, a_map: m, how: compare::How::ByName, b_map: Some(b), same_structure: true }
    };
    let mut import = ImportChanges::default();
    import.start(vec![
        pair(0, "Omitted", DataMode::U16LoHi, 0),
        pair(1, "Low", DataMode::U16LoHi, 0),
        pair(2, "High", DataMode::U16HiLo, 8),
    ]);
    import.set_skip(0, true);
    let stock = Input { name: "Stock".into(), bytes: Arc::new(vec![0; 6]) };
    import.set_inputs(Inputs {
        donor_original: stock.clone(),
        donor: Input { name: "Edited".into(), bytes: Arc::new(vec![0, 0, 3, 0, 7, 0]) },
        recipient_original: stock.clone(),
        recipient: stock,
        recipient_maps: Arc::new(Vec::new()),
        offset: 0,
        excluded: Vec::new(),
        storage: Ok(Storage::default()),
        read_only: false,
    });
    assert!(import.built().unwrap().plan.proposal.is_empty());
    let report = import.report_text("unchanged");
    assert!(report.contains("Low: overlaps “High” at B 0h"), "{report}");
    assert!(report.contains("High: overlaps “Low” at B 0h"), "{report}");
    import.set_skip(2, true);
    assert_eq!(import.built().unwrap().plan.proposal.patches[0].after, [3]);
}

#[test]
fn inferred_destination_cannot_overwrite_an_unrelated_recipient_axis() {
    use crate::compare::link::Cmd;
    let mut h = harness(donor_job());
    let recipient = &mut h.state_mut().other;
    let mut pack = Pack::new("Recipient definitions", Origin::User);
    // The first four of M0's eight inferred destination bytes are this map's X axis.
    let mut other = map("Unrelated", M0 + SHIFT + 4);
    other.element_id = recipient.active_element().element_id.clone();
    other.address = 0x2200;
    pack.maps.push(other);
    recipient.save_pack(pack).unwrap();
    command(&mut h, Cmd::Offset(SHIFT as i64));
    send(&mut h, &["M0", "M1"]);
    let built = h.state_mut().tools_mut().import.built().unwrap();
    assert_eq!(built.plan.skipped.len(), 1);
    assert_eq!(built.plan.skipped[0].reason, SkipReason::WritesAxisOf(vec!["Unrelated".into()]));
    assert_eq!(built.plan.proposal.patches.len(), 1);
    assert_eq!(built.plan.proposal.patches[0].offset, M1 + SHIFT);
    assert!(h.query_by_label_contains("axis breakpoints of Unrelated").is_some());

    // Quick copy of the inferred pair must use the same recipient memory.
    h.state_mut().a.move_cursor(M0 as i64, false);
    command(&mut h, Cmd::Copy(CopyWhat::Map, 1));
    assert!(h.state().link.note.as_deref().is_some_and(|s| s.contains("axis breakpoints of Unrelated")), "{:?}", h.state().link.note);
    assert!(h.state().b.changes.is_empty());

    h.get_by_label("Apply to B").click_accesskit();
    h.run();
    h.run();
    assert_eq!(b_saved(&h, M0 + SHIFT, 8), M0_B, "the entire conflicting map is skipped");
    assert_eq!(b_saved(&h, M1 + SHIFT, 8), [50, 50, 50, 60, 60, 60, 60, 60]);
    assert!(h.state().tools().import.report.as_ref().unwrap().text.contains("axis breakpoints of Unrelated"));
}

#[test]
fn realignment_discards_the_queued_import_until_the_new_destination_is_reviewed() {
    use crate::compare::link::Cmd;
    let first = M0 + SHIFT;
    let second = M0 + 0x500;
    let mut setup = donor_job();
    setup.b_original.copy_within(first - 4..first + 8, second - 4);
    let mut h = harness(setup);
    let recipient = &mut h.state_mut().other;
    let mut pack = Pack::new("Recipient definitions", Origin::User);
    for at in [first, second] {
        let mut m = map("M0", at);
        m.element_id = recipient.active_element().element_id.clone();
        pack.maps.push(m);
    }
    recipient.save_pack(pack).unwrap();
    command(&mut h, Cmd::Offset(SHIFT as i64));
    send(&mut h, &["M0"]);
    let import = &mut h.state_mut().tools_mut().import;
    assert_eq!(import.built().unwrap().plan.proposal.patches[0].offset, first);
    import.apply();
    command(&mut h, Cmd::Offset(0x500));
    match_maps(&mut h);
    let import = &h.state().tools().import;
    assert!(import.items.is_empty());
    assert!(import.refused.is_some());
    assert!(h.state().b.changes.is_empty());
    assert_eq!(b_saved(&h, first, 8), M0_B);
    assert_eq!(b_saved(&h, second, 8), M0_B);

    let maps = &mut h.state_mut().tools_mut().maps;
    maps.set_ticked(0, true);
    maps.send_to_import();
    h.run();
    h.run();
    assert_eq!(h.state_mut().tools_mut().import.built().unwrap().plan.proposal.patches[0].offset, second);
    h.get_by_label("Apply to B").click_accesskit();
    h.run();
    h.run();
    assert_eq!(b_saved(&h, first, 8), M0_B);
    assert_eq!(b_saved(&h, second, 8), M0_AFTER);
}

#[test]
fn changing_offset_after_drawing_rejects_an_apply_from_the_same_frame() {
    use crate::compare::link::Cmd;
    let mut h = harness(donor_job());
    command(&mut h, Cmd::Offset(SHIFT as i64));
    send(&mut h, &["M0"]);
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    let tools = s.tools.as_mut().unwrap();
    tools.import.apply();
    assert!(!tools.import.effects.is_empty());
    let _ = ctx.run_ui(Default::default(), |ui| tools.show(ui.ctx()));
    s.run(Cmd::Offset(0x500));
    let [pa, pb] = &mut s.plots;
    let panes = [
        Pane { grid: &mut s.a, plot: pa, writable: true, title: "donor".into(), hovered: true },
        Pane { grid: &mut s.b, plot: pb, writable: true, title: "recipient".into(), hovered: false },
    ];
    s.tools.as_mut().unwrap().apply(&mut s.link, panes);
    assert!(s.tools().import.refused.is_some());
    assert!(s.b.changes.is_empty());
}

#[test]
fn changing_pack_after_preview_discards_queued_import_and_old_matches() {
    let mut h = harness(donor_job());
    command(&mut h, crate::compare::link::Cmd::Offset(SHIFT as i64));
    match_maps(&mut h);
    send(&mut h, &["M0"]);
    let s = h.state_mut();
    s.tools_mut().import.apply();
    let mut pack = s.project.pack_list().next().unwrap().0.clone();
    pack.maps[0].read_only = true;
    s.project.save_pack(pack).unwrap();
    let tools = s.tools.as_mut().unwrap();
    tools.refresh_projects(&s.link, [&s.project, &s.other]);
    assert!(tools.maps.rows().is_empty());
    assert!(tools.import.items.is_empty());
    assert!(tools.import.refused.is_some());
    match_maps(&mut h);
    assert_eq!(b_bytes(&h, M0 + SHIFT, 8), M0_B);
    assert!(h.state().b.changes.is_empty());
}

fn configure_storage(project: &Project, offset: usize) {
    use le_core::checksum::{Algorithm, Block, ChecksumsFile, Order, Storage};
    let mut file = ChecksumsFile::new();
    file.blocks.push(Block::new(
        "Ordinary block",
        Algorithm::MULTIPOINT,
        std::iter::once(0..8).collect(),
        Storage { offset: offset as u64, order: Order::Little, with_complement: false },
    ));
    le_core::project::checksums::save(project.root(), &file).unwrap();
}

#[test]
fn a_quick_map_copy_uses_the_aligned_definition_while_the_maps_view_has_no_opinion() {
    use crate::compare::link::Cmd;
    let mut a = noise(0x4000, 1);
    a[M0..M0 + 8].fill(100);
    let mut h = harness(Setup {
        a_original: a.clone(),
        a_maps: vec![map("M0", M0)],
        a_writes: vec![(M0, vec![110; 8])],
        b_original: a,
        b_writes: Vec::new(),
    });
    // The recipient defines the same map at the same address, as another
    // version of one project does.
    let other = &mut h.state_mut().other;
    let mut m = map("M0", M0);
    m.element_id = other.manifest().elements[0].element_id.clone();
    let mut pack = Pack::new("maps", Origin::User);
    pack.maps = vec![m];
    other.save_pack(pack).unwrap();
    h.run();
    // Refreshing definitions starts an asynchronous local comparison.
    // Wait for those rows without asking the matching service for a partner.
    h.state_mut().tools_mut().maps.wait();
    // The maps view is there, but nothing was matched or picked in it.
    let rows = h.state().tools().maps.rows();
    assert!(!rows.is_empty() && rows.iter().all(|r| !r.comparable()), "{} rows", rows.len());
    h.state_mut().a.move_cursor(M0 as i64, false);
    command(&mut h, Cmd::Copy(CopyWhat::Map, 1));
    assert_eq!(&h.state().b.image.data()[M0..M0 + 8], &[110; 8], "{:?}", h.state().link.note);
}

#[test]
fn configured_checksum_storage_blocks_a_whole_word_and_cannot_be_unskipped() {
    use crate::compare::link::Cmd;
    let mut job = donor_job();
    job.a_maps[0].storage = DataMode::U16HiLo;
    job.a_maps[0].columns = 2;
    // The high byte differs; only the low byte intersects storage.
    job.a_writes[0].1 = vec![101, 100];
    job.b_original[M0 + SHIFT..M0 + SHIFT + 8].fill(100);
    let mut h = harness(job);
    configure_storage(&h.state().other, M0 + SHIFT + 1);
    command(&mut h, Cmd::Offset(SHIFT as i64));
    match_maps(&mut h);
    send(&mut h, &["M0"]);
    let ic = &mut h.state_mut().tools_mut().import;
    ic.set_skip(0, false);
    let built = ic.built().unwrap();
    assert!(!built.checks[0].possible(), "{:?}", built.checks[0].conflicts);
    assert!(built.checks[0].conflicts.iter().any(|c| c.text().contains("configured checksum storage")));
    assert!(built.plan.proposal.is_empty());
    h.state_mut().a.move_cursor(M0 as i64, false);
    command(&mut h, Cmd::Copy(CopyWhat::Map, 1));
    assert!(h.state().link.note.as_deref().is_some_and(|s| s.contains("checksum storage")), "{:?}", h.state().link.note);
    assert!(h.state().b.changes.is_empty());
}

#[test]
fn configured_storage_on_source_blocks_raw_selection_and_changes_invalidate_preview() {
    use crate::compare::link::Cmd;
    // The list of storage is read again now and then: here before the queued
    // Apply is carried out, and not before it.
    for read_again in [true, false] {
        let mut h = harness(donor_job());
        command(&mut h, Cmd::Offset(SHIFT as i64));
        match_maps(&mut h);
        send(&mut h, &["M0"]);
        assert!(!h.state_mut().tools_mut().import.built().unwrap().plan.proposal.is_empty());
        h.state_mut().tools_mut().import.apply();
        configure_storage(&h.state().project, M0 + 1);
        if read_again {
            h.state_mut().tools_mut().expire_storage();
        }
        h.run();
        assert!(h.state().b.changes.is_empty(), "read again: {read_again}");
        assert!(h.state().tools().import.refused.is_some(), "read again: {read_again}");
    }
    let mut h = harness(donor_job());
    command(&mut h, Cmd::Offset(SHIFT as i64));
    match_maps(&mut h);
    configure_storage(&h.state().project, M0 + 1);
    h.state_mut().a.move_cursor(M0 as i64, false);
    h.state_mut().a.move_cursor(M0 as i64 + 2, true);
    command(&mut h, Cmd::Copy(CopyWhat::Selection, 1));
    assert!(h.state().link.note.as_deref().is_some_and(|s| s.contains("checksum storage")));
    assert!(h.state().b.changes.is_empty());
}

#[test]
fn both_missing_output_labels_require_review_and_never_auto_approve_a_ratio() {
    let mut h = harness(donor_job());
    command(&mut h, crate::compare::link::Cmd::Offset(SHIFT as i64));
    match_maps(&mut h);
    send(&mut h, &["M0"]);
    let mut pair = h.state().tools().import.items[0].map.clone();
    pair.a_map.unit.clear();
    pair.b_map.as_mut().unwrap().unit.clear();
    h.state_mut().tools_mut().import.start(vec![pair]);
    h.run();
    h.run();
    assert!(h.state_mut().tools_mut().import.built().unwrap().plan.proposal.is_empty());
    h.get_by_label("I verified the units").click_accesskit();
    h.run();
    h.run();
    let import = &mut h.state_mut().tools_mut().import;
    assert!(!import.built().unwrap().plan.proposal.is_empty());
    import.set_all_modes(Mode::Percent);
    assert!(matches!(&import.built().unwrap().checks[0].transfer, Err(SkipReason::NotRatioScale(_))));
}

#[test]
fn a_click_applies_only_the_preview_that_was_on_screen() {
    let mut h = harness(donor_job());
    command(&mut h, crate::compare::link::Cmd::Offset(SHIFT as i64));
    match_maps(&mut h);
    send(&mut h, &["M0", "M1"]);
    let planned = |h: &mut Harness<'static, State>| h.state_mut().tools_mut().import.built().unwrap().plan.planned.len();
    assert_eq!(planned(&mut h), 2);
    // Storage inside M0 turns up in the very frame of the click: the plan is
    // worked out again without M0, and nobody has seen that one yet.
    configure_storage(&h.state().project, M0 + 1);
    h.state_mut().tools_mut().expire_storage();
    h.get_by_label("Apply to B").click_accesskit();
    h.run();
    assert_eq!(planned(&mut h), 1);
    assert!(h.state().b.changes.is_empty(), "nothing is written");
    assert_eq!(h.state().tools().import.refused.as_deref(), Some(REBUILT));
    // The new preview is on screen now, and a click applies it.
    h.get_by_label("Apply to B").click_accesskit();
    h.run();
    assert_eq!(h.state().b.changes.len(), 1, "{:?}", h.state().tools().import.refused);
    assert_eq!(b_bytes(&h, M0 + SHIFT, 8), M0_B);
    assert_eq!(b_bytes(&h, M1 + SHIFT, 8), [50, 50, 50, 60, 60, 60, 60, 60]);
    assert_eq!(h.state().tools().import.refused, None);
}

#[test]
fn a_preview_replaced_while_the_mouse_is_down_is_not_applied_on_release() {
    let mut h = harness(donor_job());
    command(&mut h, crate::compare::link::Cmd::Offset(SHIFT as i64));
    match_maps(&mut h);
    send(&mut h, &["M0", "M1"]);
    let at = h.get_by_label("Apply to B").rect().center();
    h.hover_at(at);
    h.run_steps(3);
    // Few frames: a button held long is not a click.
    h.drag_at(at);
    h.run_steps(1);
    // Storage outside both maps: another plan, and the button stays where it is.
    let plan = h.state().tools().import.shown;
    configure_storage(&h.state().project, 0x10);
    h.state_mut().tools_mut().expire_storage();
    h.run_steps(1);
    assert_ne!(h.state().tools().import.shown, plan, "the plan on screen is another one");
    h.drop_at(at);
    h.run_steps(1);
    assert!(h.state().b.changes.is_empty());
    assert_eq!(h.state().tools().import.refused.as_deref(), Some(REBUILT));
}
