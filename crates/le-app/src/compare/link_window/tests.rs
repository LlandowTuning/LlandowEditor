use super::*;
use crate::grid::MapLabel;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

const LEN: usize = 4096;
const SHIFT: usize = 256;

struct Pair {
    window: CompareWindow,
    link: Link,
    grids: [HexGrid; 2],
    plots: [Plot2D; 2],
    projects: Option<[le_core::project::Project; 2]>,
    shared: bool,
    /// What the window asked of the project windows in its last frame.
    asks: Vec<Ask>,
}

fn sources<'a>(grids: &'a mut [HexGrid; 2], plots: &'a mut [Plot2D; 2]) -> [Pane<'a>; 2] {
    let [a, b] = grids;
    let [pa, pb] = plots;
    [
        Pane { grid: a, plot: pa, writable: true, title: "Working copy".into(), hovered: false },
        Pane { grid: b, plot: pb, writable: false, title: "Original".into(), hovered: false },
    ]
}

fn file(shift: usize) -> HexGrid {
    let bytes = (0..LEN)
        .map(|i| {
            let at = i.saturating_sub(shift);
            let base = 28 + ((at / 32) % 6) * 12 + (at % 32) * 3;
            (base + if shift == 0 && (0x700..0x7c0).contains(&at) { 21 } else { 0 }) as u8
        })
        .collect();
    let mut grid = HexGrid::new(Image::new(bytes));
    for (start, name) in [(0x100, "Driver request"), (0x600, "Engine speed limit"), (0x700, "Torque limit"), (0x800, "Boost target")] {
        let start = start + shift;
        let range = start..start + 192;
        grid.map_bands.push((range.clone(), false));
        grid.map_labels.push(MapLabel {
            layout: None,
            range,
            text: format!("{name}  16×12"),
            axes: vec![(start - 32..start - 16, "X"), (start - 16..start - 4, "Y")],
            pack_id: "powertrain".into(),
            map_id: name.into(),
            step: 16,
            potential: false,
        });
    }
    grid
}

fn harness() -> Harness<'static, Pair> {
    let mut link = Link::new(0, 1);
    link.offset = SHIFT as i64;
    let mut plots = [Plot2D::default(), Plot2D::default()];
    plots[0].span_cells = 1024;
    let window = CompareWindow::with_layout(
        CompareLayout { side_by_side: true, strip_height: [174.0; 2], ..Default::default() },
        &Default::default(),
    );
    let state = Pair { window, link, grids: [file(0), file(SHIFT)], plots, projects: None, shared: false, asks: Vec::new() };
    let mut h = Harness::builder().with_size([1720.0, 840.0]).with_max_steps(32).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, s: &mut Pair| {
            if s.window.layout.map_list
                && let Some([a, b]) = &s.projects
            {
                s.window.prepare_maps(
                    [
                        Some((a, &s.grids[0], Some(&a.versions().working_base_version_id))),
                        Some((if s.shared { a } else { b }, &s.grids[1], Some(&b.versions().working_base_version_id))),
                    ],
                    s.link.offset,
                    &Default::default(),
                );
            }
            s.link.before(sources(&mut s.grids, &mut s.plots), &Colours::LIGHT);
            let asks = s.window.show(ui, &mut s.link, sources(&mut s.grids, &mut s.plots), &Colours::LIGHT);
            s.asks.extend(asks);
        },
        state,
    );
    h.run();
    h
}

#[test]
fn the_window_opens_at_the_project_windows_address_whatever_its_row_height() {
    let mut window = CompareWindow::default();
    let mut grid = file(0);
    // A drawn project window: its rows are taller than a grid's that has not been drawn.
    egui::__run_test_ui(|ui| {
        ui.set_min_size(egui::vec2(900.0, 300.0));
        grid.show(ui);
    });
    grid.set_zoom(2.0);
    egui::__run_test_ui(|ui| {
        ui.set_min_size(egui::vec2(900.0, 300.0));
        grid.show(ui);
    });
    grid.scroll_to_offset(0x800);
    let top = grid.top_offset();
    assert_ne!(grid.row_height(), window.grids[0].row_height(), "the case needs rows of another height");
    window.sync(0, &grid, &Plot2D::default());
    assert_eq!(window.grids[0].top_offset(), top);
}

#[test]
fn each_title_has_a_reference_menu_that_asks_for_the_version_picked() {
    use crate::compare::side::Reference;
    let mut h = harness();
    assert!(h.query_by_label("Side A reference").is_none(), "no menu without versions to offer");
    let choice = ReferenceChoice {
        current: Reference::Original,
        options: vec![
            (Reference::Original, "Original".into()),
            (Reference::None, "none".into()),
            (Reference::Version("v1".into()), "Stage 1".into()),
        ],
    };
    h.state_mut()
        .window
        .set_references([Some(choice.clone()), Some(ReferenceChoice { current: Reference::Version("v1".into()), ..choice })]);
    h.run();
    assert!(h.query_by_label("Side B reference").is_some());
    h.state_mut().asks.clear();
    h.get_by_label("Side A reference").click();
    h.run();
    h.get_by_label("Stage 1").click();
    h.run();
    assert!(h.state().asks.contains(&Ask::Reference(0, Reference::Version("v1".into()))), "{:?}", h.state().asks);
}

#[test]
fn first_sync_inherits_the_plot_and_renames_refresh_without_resetting_zoom() {
    let mut window = CompareWindow::default();
    let mut grid = file(0);
    let mut plot = Plot2D::default();
    plot.start = 0x500;
    plot.span_cells = 768;
    window.sync(0, &grid, &plot);
    assert_eq!((window.plots[0].start, window.plots[0].span_cells), (0x500, 768));
    window.plots[0].span_cells = 384;
    grid.map_labels[0].text = "Reviewed request".into();
    window.sync(0, &grid, &plot);
    assert_eq!(window.grids[0].map_labels[0].text, "Reviewed request");
    assert_eq!(window.plots[0].span_cells, 384);
}

#[test]
fn a_legacy_layout_keeps_names_and_defaults_to_visible_locations() {
    let mut layout: CompareLayout = serde_json::from_str(r#"{"sideBySide":true,"mapNames":[false,true],"hexArea":false}"#).unwrap();
    assert!(layout.side_by_side && !layout.hex_area);
    assert_eq!(layout.map_names, [false, true]);
    assert_eq!(layout.map_locations, [true; 2]);
    assert!(!layout.map_list);
    layout.map_locations = [true, false];
    layout.map_list = true;
    let value = serde_json::to_value(&layout).unwrap();
    assert_eq!(serde_json::from_value::<CompareLayout>(value).unwrap(), layout);
}

fn click(h: &mut Harness<'static, Pair>, label: &str) {
    h.get_by_label(label).click();
    h.run();
}

fn check_locations(h: &Harness<'_, Pair>, shown: [bool; 2]) {
    let window = &h.state().window;
    assert_eq!(window.layout.map_locations, shown);
    for (side, visible) in shown.into_iter().enumerate() {
        let grid = &window.grids[side];
        assert_eq!(grid.map_locations, visible);
        assert_eq!(h.query_by_label(["Map locations in A", "Map locations in B"][side]).is_some(), visible);
        let at = 0x100 + side * SHIFT;
        assert_eq!(grid.map_band_at(at), visible.then_some(false));
        assert!(grid.map_at(at).is_some(), "hiding locations keeps navigation available");
        assert!(h.state().grids[side].map_locations, "the source editor is unchanged");
    }
}

#[test]
fn map_locations_target_a_b_or_both_from_either_ribbon_tab() {
    let mut h = harness();
    check_locations(&h, [true, true]);
    click(&mut h, "Side A");
    click(&mut h, "Map locations");
    check_locations(&h, [false, true]);
    assert!(h.state().window.layout_changed);
    click(&mut h, "Compare");
    click(&mut h, "Side B");
    click(&mut h, "Map locations");
    check_locations(&h, [false, false]);
    click(&mut h, "Both sides");
    click(&mut h, "Map locations");
    check_locations(&h, [true, true]);
    click(&mut h, "Names in A");
    assert_eq!(h.state().window.layout.map_names, [false, true]);
    check_locations(&h, [true, true]);
}

#[test]
fn a_marker_jumps_to_its_own_map_and_the_connected_side_applies_the_offset_once() {
    let mut h = harness();
    // The map in B starts exactly halfway through the file, beyond the initial plot.
    assert_eq!(h.state().window.plots[0].span_cells, 1024);
    click(&mut h, "Map locations in B");
    assert_eq!(h.state().window.grids.each_ref().map(|g| g.cursor), [0x700, 0x800]);
    assert_eq!(h.state().window.active, 1);
    assert!(h.state().window.grids.iter().all(|g| g.active_map().unwrap().text.starts_with("Torque limit")));
    #[cfg(feature = "render-tests")]
    if let Some(dir) = std::env::var_os("LT_RENDER_DIR") {
        h.hover_at(Pos2::new(4.0, 4.0));
        h.run();
        h.render().unwrap().save(std::path::Path::new(&dir).join("compare-map-locations.png")).unwrap();
    }
    let track = h.get_by_label("Map locations in A").rect();
    let at = Pos2::new(track.left() + track.width() * 0x140 as f32 / LEN as f32, track.center().y);
    h.hover_at(at);
    h.run();
    h.drag_at(at);
    h.run();
    h.drop_at(at);
    h.run();
    assert_eq!(h.state().window.grids.each_ref().map(|g| g.cursor), [0x100, 0x200]);
    assert_eq!(h.state().window.active, 0);
}

fn mapped_projects(h: &mut Harness<'static, Pair>, root: &std::path::Path) {
    use le_core::{
        DataMode,
        maps::{MapDef, Origin, Pack},
        project::Project,
    };
    let s = h.state_mut();
    s.projects = Some([0, 1].map(|side| {
        let suffix = ["A", "B"][side];
        let grid = &mut s.grids[side];
        let mut project = Project::create(&root.join(format!("side-{suffix}.ltproj")), suffix, grid.image.data().to_vec()).unwrap();
        let mut pack = Pack::new(["Calibration", "Factory settings"][side], Origin::User);
        for label in &grid.map_labels {
            let name = format!("{} {suffix}", label.map_id);
            let mut map = MapDef::new(&name, &project.manifest().elements[0].element_id, label.range.start as u64, 16, 12, DataMode::U8);
            map.folder = "Engine".into();
            pack.maps.push(map);
        }
        project.save_pack(pack).unwrap();
        crate::maps_ui::set_map_bands(Some(&project), grid, false);
        project
    }));
    h.run();
}

#[test]
fn map_list_browses_each_project_and_jumps_from_the_read_only_side() {
    let dir = crate::services::extensions::tests::TempDir::new("two-map-lists");
    let mut h = harness();
    mapped_projects(&mut h, &dir.0);
    click(&mut h, "Map list");
    h.get_by_label("Calibration");
    h.get_by_label("Factory settings");
    click(&mut h, "Torque limit B");
    assert_eq!(h.state().window.grids.each_ref().map(|g| g.cursor), [0x700, 0x800]);
    assert_eq!(h.state().window.active, 1);
    assert!(h.state().window.grids.iter().all(|g| !g.has_selection() && g.edits.is_empty()));
    #[cfg(feature = "render-tests")]
    if let Some(dir) = std::env::var_os("LT_RENDER_DIR") {
        h.hover_at(Pos2::new(4.0, 4.0));
        h.run();
        h.render().unwrap().save(std::path::Path::new(&dir).join("compare-map-list.png")).unwrap();
    }

    click(&mut h, "Calibration");
    assert!(h.query_by_label("Boost target A").is_none());
    h.get_by_label("Boost target B");
    click(&mut h, "Calibration");
    h.state_mut().link.connect = false;
    click(&mut h, "Boost target A");
    assert_eq!(h.state().window.grids.each_ref().map(|g| g.cursor), [0x800, 0x800]);
    // Both lists stay in view; one search narrows both.
    h.get_by_label("Calibration");
    h.get_by_label("Factory settings");
    h.get_by_label("Search maps").focus();
    h.run();
    h.get_by_label("Search maps").type_text("Torque");
    h.run();
    h.get_by_label("Torque limit A");
    h.get_by_label("Torque limit B");
    assert!(h.query_by_label("Boost target A").is_none());
    click(&mut h, "Close map list");
    assert!(!h.state().window.layout.map_list);
    click(&mut h, "Compare");
    click(&mut h, "Map list");
    h.get_by_label("Torque limit B");
}

#[test]
fn versions_show_a_single_map_tree_and_reload_after_pack_changes() {
    let dir = crate::services::extensions::tests::TempDir::new("shared-map-list");
    let mut h = harness();
    mapped_projects(&mut h, &dir.0);
    h.state_mut().shared = true;
    click(&mut h, "Map list");
    h.get_by_label("Calibration");
    assert!(h.query_by_label("Factory settings").is_none());
    let p = &mut h.state_mut().projects.as_mut().unwrap()[0];
    let mut pack = p.pack_list().next().unwrap().0.clone();
    pack.maps[0].name = "Updated request".into();
    p.save_pack(pack).unwrap();
    h.run();
    h.get_by_label("Updated request");
    h.set_size(egui::vec2(680.0, 540.0));
    h.run();
    h.get_by_label("Close map list");
    let edge = h.get_by_label("Updated request").rect().right();
    assert!(edge < h.ctx.content_rect().right() - 370.0, "sidebar ends at {edge}, leaving room for both panes and the link bar");
}

#[test]
fn a_large_map_list_reveals_keyboard_jumps_and_keeps_the_other_project_in_reach() {
    use le_core::{
        DataMode,
        maps::{MapDef, Origin, Pack},
    };
    let dir = crate::services::extensions::tests::TempDir::new("long-map-list");
    let mut h = harness();
    mapped_projects(&mut h, &dir.0);
    let s = h.state_mut();
    let p = &mut s.projects.as_mut().unwrap()[0];
    let mut pack = Pack::new("Detected", Origin::Scan);
    for at in 0..1024 {
        pack.maps.push(MapDef::new(&format!("Candidate {at}"), &p.manifest().elements[0].element_id, at, 1, 1, DataMode::U8));
    }
    p.save_pack(pack).unwrap();
    crate::maps_ui::set_map_bands(Some(p), &mut s.grids[0], false);
    h.run();
    click(&mut h, "Map list");
    h.get_by_label("Factory settings");
    assert!(h.query_by_label("Candidate 1023").is_none());
    h.state_mut().window.show_at(0, 1023);
    h.run();
    h.get_by_label("Candidate 1023");
    h.get_by_label("Factory settings");
    // A's long list scrolls on its own: B's stays in reach beside the other file.
    h.get_by_label("Factory settings");
}

#[test]
fn map_filter_popup_and_chip_filter_both_projects_by_their_own_definitions() {
    let dir = crate::services::extensions::tests::TempDir::new("compare-map-filter");
    let mut h = harness();
    mapped_projects(&mut h, &dir.0);
    let s = h.state_mut();
    for (i, project) in s.projects.as_mut().unwrap().iter_mut().enumerate() {
        let mut pack = project.pack_list().next().unwrap().0.clone();
        // Different potential maps in each project catch filtering by A alone.
        pack.maps[2 + i].potential = true;
        project.save_pack(pack).unwrap();
        crate::maps_ui::set_map_bands(Some(project), &mut s.grids[i], false);
    }
    h.run();
    click(&mut h, "Map list");
    click(&mut h, "Filters");
    h.get_by_label("Filter maps");
    click(&mut h, "Only potential");
    #[cfg(feature = "render-tests")]
    if let Some(dir) = std::env::var_os("LT_RENDER_DIR") {
        h.hover_at(Pos2::new(4.0, 4.0));
        h.run();
        h.render().unwrap().save(std::path::Path::new(&dir).join("compare-map-filters.png")).unwrap();
    }
    h.key_press(Key::Escape);
    h.run();
    h.get_by_label("Torque limit A");
    h.get_by_label("Boost target B");
    assert!(h.query_by_label("Torque limit B").is_none());
    assert!(h.query_by_label("Boost target A").is_none());
    h.get_by_label_contains("✕").click();
    h.run();
    h.get_by_label("Torque limit B");
    h.get_by_label("Boost target A");
}

#[test]
fn grouping_and_symbol_controls_apply_to_both_map_trees_and_survive_side_switches() {
    let dir = crate::services::extensions::tests::TempDir::new("compare-map-groups");
    let mut h = harness();
    mapped_projects(&mut h, &dir.0);
    let s = h.state_mut();
    for (i, project) in s.projects.as_mut().unwrap().iter_mut().enumerate() {
        let mut pack = project.pack_list().next().unwrap().0.clone();
        pack.maps[0].symbol = ["DRQ_A", "DRQ_B"][i].into();
        project.save_pack(pack).unwrap();
    }
    h.run();
    click(&mut h, "Map list");
    h.get_by_label("Search maps");
    assert_eq!(h.query_all_by_label("Engine").count(), 2);
    click(&mut h, "View by item type");
    assert_eq!(h.query_all_by_label("Tables").count(), 2);
    assert_eq!(h.query_all_by_label("Engine").count(), 0);
    click(&mut h, "Show IDs");
    h.get_by_label("Driver request A  (DRQ_A)");
    h.get_by_label("Driver request B  (DRQ_B)");
    click(&mut h, "View by folders");
    assert_eq!(h.query_all_by_label("Engine").count(), 2);
    assert!(h.query_by_label("Tables").is_none());
    click(&mut h, "Show IDs");
    h.get_by_label("Driver request A");
    h.get_by_label("Driver request B");
}

#[test]
fn shared_map_tree_filters_the_active_version_and_refreshes_after_a_change() {
    let dir = crate::services::extensions::tests::TempDir::new("map-filter-images");
    let mut h = harness();
    mapped_projects(&mut h, &dir.0);
    let s = h.state_mut();
    s.shared = true;
    // Same revision and definitions on both sides, distinct zero-filled maps.
    for (grid, start) in s.grids.iter_mut().zip([0x100, 0x700]) {
        let mut bytes = grid.image.data().to_vec();
        bytes[start..start + 192].fill(0);
        grid.reload(grid.image.data().to_vec(), bytes);
    }
    click(&mut h, "Map list");
    click(&mut h, "Filters");
    click(&mut h, "Only 0");
    h.key_press(Key::Escape);
    h.run();
    h.get_by_label("Driver request A");
    assert!(h.query_by_label("Torque limit A").is_none());
    click(&mut h, "Side B");
    h.get_by_label("Torque limit A");
    assert!(h.query_by_label("Driver request A").is_none());
    let grid = &mut h.state_mut().grids[1];
    grid.reload(vec![1; LEN], vec![1; LEN]);
    h.run();
    h.get_by_label("No matching maps.");
    click(&mut h, "Side A");
    h.get_by_label("Driver request A");
}

#[test]
fn changed_filter_uses_each_projects_own_baseline() {
    let dir = crate::services::extensions::tests::TempDir::new("map-filter-baseline");
    let mut h = harness();
    mapped_projects(&mut h, &dir.0);
    for (grid, address) in h.state_mut().grids.iter_mut().zip([0x600, 0x900]) {
        let mut baseline = grid.image.data().to_vec();
        baseline[address] ^= 1;
        grid.compare_with(baseline);
    }
    click(&mut h, "Map list");
    click(&mut h, "Filters");
    click(&mut h, "Changed from reference");
    h.key_press(Key::Escape);
    h.run();
    h.get_by_label("Engine speed limit A");
    h.get_by_label("Boost target B");
    assert!(h.query_by_label("Engine speed limit B").is_none());
    assert!(h.query_by_label("Boost target A").is_none());
    h.get_by_label("6 hidden");
    click(&mut h, "Filters");
    click(&mut h, "Reset");
    h.key_press(Key::Escape);
    h.run();
    h.get_by_label("Boost target A");
}

#[test]
fn using_sync_offset_is_explicit_and_follows_the_active_side_in_both_layouts() {
    let mut h = harness();
    h.state_mut().link.connect = false;
    h.state_mut().link.offset = 0;
    h.state_mut().link.sync_offset = Some(0x100);
    h.run();
    let button = h.get_by_label("Use sync offset (+0x100)").rect();
    let centre = h.ctx.content_rect().center().x;
    assert!(button.left() >= centre - BAR_W / 2. && button.right() <= centre + BAR_W / 2.);
    assert_eq!(h.state().link.offset, 0);
    click(&mut h, "Use sync offset (+0x100)");
    assert_eq!(h.state().link.offset, 0x100);
    assert!(!h.state().link.connect);
    assert!(h.query_by_label_contains("Use sync offset").is_none());

    h.state_mut().window.layout.side_by_side = false;
    h.state_mut().window.active = 1;
    h.state_mut().link.sync_offset = Some(0x180);
    h.run();
    assert_eq!(h.state().link.offset, 0x100);
    click(&mut h, "Use sync offset (-0x180)");
    assert_eq!(h.state().link.offset, 0x180);
    assert!(!h.state().link.connect);
    assert!(h.query_by_label_contains("Use sync offset").is_none());
}

#[test]
fn narrow_centre_bar_keeps_commands_between_the_panes_and_results_readable() {
    let mut h = harness();
    // The column is taller than before, with larger buttons: it fits a tall window and scrolls in a short one.
    h.set_size(egui::vec2(1720.0, 1000.0));
    let link = &mut h.state_mut().link;
    link.tolerance = 20;
    link.transfer = crate::compare::link::Transfer::Difference;
    link.candidates = (0..8).map(|i| le_core::compare::Candidate { offset: i + SHIFT as i64, score: 1.0 }).collect();
    let note = "Found matching maps in both projects. Use the arrows to move between the results.";
    link.note = Some(note.into());
    h.run();
    let centre = h.ctx.content_rect().center().x;
    for name in [
        "Offset of the other file",
        "At cursor",
        "Find the cursor in A",
        "Find the cursor in B",
        "Copy map to A",
        "Copy map to B",
        "Next place found",
        "First difference",
        "Last difference",
        "Previous change in A",
        "Next change in B",
        "Copy a selection as it is made",
        "Stop comparing",
    ] {
        let r = h.get_by_label(name).rect();
        assert!(r.left() >= centre - 48.0 && r.right() <= centre + 48.0, "{name} outside the centre column at {r:?}");
    }
    assert!(h.get_by_label(note).rect().width() > BAR_W);
    let stop = h.get_by_label("Stop comparing").rect();
    assert!(stop.bottom() < h.ctx.content_rect().bottom(), "{stop:?}");
    #[cfg(feature = "render-tests")]
    if let Some(dir) = std::env::var_os("LT_RENDER_DIR") {
        h.hover_at(Pos2::new(4.0, 4.0));
        h.run();
        h.render().unwrap().save(std::path::Path::new(&dir).join("compare-centre-bar.png")).unwrap();
    }
    click(&mut h, "Next place found");
    assert_eq!(h.state().link.offset, SHIFT as i64 + 1);
    click(&mut h, "Previous place found");
    assert_eq!(h.state().link.offset, SHIFT as i64);
}

#[test]
fn short_comparison_scrolls_the_centre_bar_independently() {
    let mut h = harness();
    click(&mut h, "Map list");
    h.set_size(egui::vec2(680.0, 540.0));
    h.run();
    let before = h.state().window.grids.each_ref().map(|g| g.cursor);
    let centre = h.get_by_label("Offset of the other file").rect().center();
    h.hover_at(centre);
    h.run();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, -800.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    });
    h.run();
    let stop = h.get_by_label("Stop comparing").rect();
    assert!(h.ctx.content_rect().contains_rect(stop), "bottom action at {stop:?}");
    assert_eq!(h.state().window.grids.each_ref().map(|g| g.cursor), before);
}

#[test]
fn view_commands_target_a_b_and_both_without_copying_the_other_sides_byte_order() {
    use crate::chrome::Cmd;
    use le_core::view::{Base, Show};
    let mut window = CompareWindow { both: false, active: 0, ..Default::default() };
    window.apply_view_commands(&[Cmd::Width(2, false), Cmd::HiLo(true), Cmd::Base(Base::Binary)]);
    window.active = 1;
    window.apply_view_commands(&[Cmd::Width(4, false), Cmd::HiLo(false), Cmd::Base(Base::Decimal)]);
    assert_eq!(window.grids[0].view.mode.width(), 2);
    assert_eq!(window.grids[0].view.base, Base::Binary);
    assert_eq!(window.grids[1].view.base, Base::Decimal);
    window.both = true;
    window.apply_view_commands(&[Cmd::Width(4, true), Cmd::Show(Show::Difference)]);
    for (i, grid) in window.grids.iter().enumerate() {
        assert_eq!(grid.view.hilo(), i == 0);
        assert!(grid.view.mode.is_float());
        assert_eq!(grid.view.show, Show::Difference);
        assert!(!grid.changes.can_undo());
    }
}

fn open_box(h: &mut Harness<'static, Pair>, structure: bool) {
    let s = h.state_mut();
    s.link.separate = true;
    s.link.settings.structure = structure;
    let mut panes = sources(&mut s.grids, &mut s.plots);
    panes[1].writable = true;
    s.link.open_transfer_maps(1, vec![("driver".into(), "Driver request".into())], &panes);
    s.link.dialog_at = Some(COMPARE);
    h.run();
}

#[test]
fn the_transfer_values_box_offers_the_modes_filters_and_structure_and_keeps_its_choices() {
    use crate::compare::link::Transfer;
    let mut h = harness();
    open_box(&mut h, false);
    for label in ["Difference", "Percent", "Absolute", "Transfer nothing"] {
        h.get_by_role_and_label(egui::Role::RadioButton, label);
    }
    for label in [
        "Even unchanged",
        "Map: only where source above target",
        "Map: only where source below target",
        "Axis: only where source above target",
        "Transfer map structure",
        "OK",
        "Cancel",
    ] {
        h.get_by_label(label);
    }
    h.get_by_label_contains("Driver request, from A (Working copy) to B (Original)");
    h.get_by_label("Changes are relative to each project's own Original");
    assert!(h.get_by_label("Axis: only where source above target").accesskit_node().is_disabled(), "axes are not transferred");
    assert!(h.get_by_label("Even unchanged").accesskit_node().is_disabled() == (h.state().link.transfer != Transfer::Absolute));
    assert!(h.get_by_label("Transfer map structure with folder").accesskit_node().is_disabled(), "folder needs the structure");
    #[cfg(feature = "render-tests")]
    if let Some(dir) = std::env::var_os("LT_RENDER_DIR") {
        h.hover_at(Pos2::new(4.0, 4.0));
        h.run();
        h.render().unwrap().save(std::path::Path::new(&dir).join("compare-transfer-values.png")).unwrap();
    }
    // Choosing a mode is the bar's Values as choice too.
    h.get_by_role_and_label(egui::Role::RadioButton, "Absolute").click();
    h.run();
    assert_eq!(h.state().link.transfer, Transfer::Absolute);
    assert!(!h.get_by_label("Even unchanged").accesskit_node().is_disabled());
    click(&mut h, "Map: only where source above target");
    click(&mut h, "Transfer map structure");
    click(&mut h, "Transfer map structure with folder");
    let kept = h.state().link.settings.clone();
    assert!(kept.only_above && kept.structure && !kept.folder && kept.values, "{kept:?}");
    h.get_by_role_and_label(egui::Role::RadioButton, "Transfer nothing").click();
    h.run();
    assert!(!h.state().link.settings.values);
    // Cancel closes it and writes nothing.
    click(&mut h, "Cancel");
    assert!(h.state().link.dialog.is_none());
    assert!(h.state().grids.iter().all(|g| g.changes.is_empty()));
}

#[test]
fn the_transfer_box_has_no_structure_choice_between_versions_of_one_project() {
    let mut h = harness();
    open_box(&mut h, false);
    h.state_mut().link.dialog.as_mut().unwrap().can_structure = false;
    h.run();
    assert!(h.get_by_label("Transfer map structure").accesskit_node().is_disabled());
}

#[test]
fn the_bar_arrows_that_cannot_apply_are_greyed_and_a_map_copy_opens_the_box() {
    let mut h = harness();
    // No selection and no cursor in a map: those arrows are off.
    assert!(h.get_by_label("Find the selection in A").accesskit_node().is_disabled());
    assert!(h.get_by_label("Copy selection to B").accesskit_node().is_disabled());
    assert!(h.get_by_label("Copy map to A").accesskit_node().is_disabled());
    assert!(!h.get_by_label("Find the cursor in A").accesskit_node().is_disabled());
    // With the cursor in B's map, copying it into A (writable) opens the box, and nothing is written.
    h.state_mut().window.grids[1].jump(0x100 + SHIFT);
    h.run();
    h.run();
    click(&mut h, "Copy map to A");
    assert!(h.state().link.dialog.is_some(), "{:?}", h.state().link.note);
    h.get_by_label("Transfer values");
    assert!(h.state().grids.iter().all(|g| g.changes.is_empty()));
}

#[test]
fn the_bar_has_bold_headings_and_larger_buttons() {
    let h = harness();
    for label in ["Offset", "Tolerance", "Result", "Differences", "Maps"] {
        h.get_by_label(label);
    }
    for label in ["Connect", "Search as the cursor moves", "Copy a selection as it is made"] {
        h.get_by_role_and_label(egui::Role::CheckBox, label);
    }
    for label in [
        "First change in A",
        "Last change in A",
        "First change in B",
        "Last change in B",
        "First difference",
        "Find the cursor in A",
        "Copy map to B",
    ] {
        let r = h.get_by_label(label).rect();
        assert!(r.width() >= 21.0 && r.height() >= 21.0, "{label} is {:?}", r.size());
    }
}

#[test]
fn the_stacked_bar_has_the_same_sections_in_a_row() {
    let mut h = harness();
    h.state_mut().window.layout.side_by_side = false;
    h.set_size(egui::vec2(1720.0, 900.0));
    h.run();
    h.run();
    for label in ["Offset", "Tolerance", "Result", "Differences", "Maps"] {
        h.get_by_label(label);
    }
    for label in ["Find the cursor in A", "Find the cursor in B", "First change in A", "Last change in B", "Stop comparing"] {
        let r = h.get_by_label(label).rect();
        assert!(h.ctx.content_rect().contains_rect(r), "{label} at {r:?}");
        assert!(r.width() >= 21.0 && r.height() >= 21.0, "{label} is {:?}", r.size());
    }
    #[cfg(feature = "render-tests")]
    if let Some(dir) = std::env::var_os("LT_RENDER_DIR") {
        h.hover_at(Pos2::new(4.0, 4.0));
        h.run();
        h.render().unwrap().save(std::path::Path::new(&dir).join("compare-stacked.png")).unwrap();
    }
}

// --- the map lists beside each file ----------------------------------------------------------

/// The two projects, with B's maps changed so that every mark appears: B lacks
/// "Boost target B" (so A's is missing in B) and has "Extra B" where A has
/// nothing (so it is missing in A). A's "Torque limit A" differs from B's by
/// its bytes; the other two maps agree.
fn marked_projects(h: &mut Harness<'static, Pair>, root: &std::path::Path) {
    mapped_projects(h, root);
    let s = h.state_mut();
    let p = &mut s.projects.as_mut().unwrap()[1];
    let mut pack = p.pack_list().next().unwrap().0.clone();
    pack.maps.retain(|m| m.name != "Boost target B");
    let element = p.manifest().elements[0].element_id.clone();
    pack.maps.push(le_core::maps::MapDef::new("Extra B", &element, 0xE00, 4, 4, le_core::DataMode::U8));
    p.save_pack(pack).unwrap();
    h.run();
}

fn disabled(h: &Harness<'_, Pair>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn lists_sit_beside_each_file_for_two_projects_and_follow_the_map_list_button() {
    let dir = crate::services::extensions::tests::TempDir::new("side-lists-place");
    let mut h = harness();
    mapped_projects(&mut h, &dir.0);
    assert!(h.query_by_label("Transfer to B →").is_none(), "off until Map list is on");
    click(&mut h, "Map list");
    for stacked in [false, true] {
        if stacked {
            h.state_mut().window.layout.side_by_side = false;
            h.set_size(egui::vec2(1720.0, 900.0));
            h.run();
            h.run();
        }
        let screen = h.ctx.content_rect();
        let (a, b) = (h.get_by_label("Transfer to B →").rect(), h.get_by_label("← Transfer to A").rect());
        assert!(a.left() < screen.left() + 40.0 && a.right() < screen.center().x - 200.0, "A's list is at the far left: {a:?}");
        assert!(b.right() > screen.right() - 40.0 && b.left() > screen.center().x + 200.0, "B's list is at the far right: {b:?}");
        // The files sit between the lists.
        for (side, list) in [(0, a), (1, b)] {
            let track = h.get_by_label(["Map locations in A", "Map locations in B"][side]).rect();
            assert!(if side == 0 { track.left() > list.right() } else { track.right() < list.left() }, "{track:?} against {list:?}");
        }
    }
    click(&mut h, "Map list");
    assert!(h.query_by_label("Transfer to B →").is_none() && h.query_by_label("← Transfer to A").is_none());
    // Versions of one project keep the one panel and have no transfer between them.
    h.state_mut().shared = true;
    click(&mut h, "Map list");
    h.get_by_label("Calibration");
    assert!(h.query_by_label("Transfer to B →").is_none());
    assert!(disabled(&h, "Select missing maps") && disabled(&h, "Select differing maps"));
}

#[test]
fn every_row_is_marked_missing_differs_or_same_and_the_marks_follow_the_offset_and_the_bytes() {
    use crate::compare::link::map_state::MapState::{Differs, Missing, Same};
    let dir = crate::services::extensions::tests::TempDir::new("side-lists-marks");
    let mut h = harness();
    marked_projects(&mut h, &dir.0);
    click(&mut h, "Map list");
    let marks = |h: &Harness<'_, Pair>, side: usize, names: &[&str]| -> Vec<_> {
        names.iter().map(|n| h.state().window.map_list.sides.state_named(side, n)).collect()
    };
    let a = ["Driver request A", "Engine speed limit A", "Torque limit A", "Boost target A"];
    assert_eq!(marks(&h, 0, &a), [Some(Same), Some(Same), Some(Differs), Some(Missing)]);
    let b = ["Driver request B", "Engine speed limit B", "Torque limit B", "Extra B"];
    assert_eq!(marks(&h, 1, &b), [Some(Same), Some(Same), Some(Differs), Some(Missing)], "B's side uses the offset the other way");
    // Each mark says so in words.
    h.get_by_label_contains("Boost target A: Missing in B");
    h.get_by_label_contains("Torque limit B: Differs from A");
    h.get_by_label_contains("Driver request A: The same in B");
    // Another offset puts every map somewhere else: nothing lines up, so every map is missing.
    h.state_mut().link.offset = 0x20;
    h.run();
    assert!(marks(&h, 0, &a).iter().all(|m| *m == Some(Missing)), "{:?}", marks(&h, 0, &a));
    h.state_mut().link.offset = SHIFT as i64;
    h.run();
    assert_eq!(marks(&h, 0, &a)[0], Some(Same));
    // A change of the bytes of B's map shows at once.
    let g = &mut h.state_mut().grids[1];
    let at = 0x100 + SHIFT;
    let before = g.image.data()[at..at + 1].to_vec();
    g.commit(le_core::edit::Proposal {
        label: "edit".into(),
        patches: vec![le_core::edit::Patch { offset: at, before: before.clone(), after: vec![before[0].wrapping_add(1)] }],
        cells: 1,
        clamped: 0,
        merge_key: None,
    });
    h.run();
    assert_eq!(marks(&h, 0, &a)[0], Some(Differs));
    assert_eq!(marks(&h, 1, &b)[0], Some(Differs));
    // The chips narrow each list to one kind.
    click(&mut h, "Show maps of A missing in B");
    h.get_by_label("Boost target A");
    assert!(h.query_by_label("Torque limit A").is_none() && h.query_by_label("Calibration").is_some_and(|_| true));
    h.get_by_label("Torque limit B");
    click(&mut h, "Show maps of A that differ from B");
    h.get_by_label("Driver request A");
    h.get_by_label("Torque limit A");
    assert!(h.query_by_label("Boost target A").is_none());
    click(&mut h, "Show all maps of A");
    h.get_by_label("Boost target A");
}

#[test]
fn selecting_by_click_ctrl_click_and_ctrl_a_and_the_ribbon_commands() {
    let dir = crate::services::extensions::tests::TempDir::new("side-lists-select");
    let mut h = harness();
    marked_projects(&mut h, &dir.0);
    click(&mut h, "Map list");
    let selected = |h: &Harness<'_, Pair>, side: usize| {
        let mut v = h.state().window.map_list.sides.selected(side);
        v.sort();
        v
    };
    // A click selects the map and takes the hex view to it, as before.
    click(&mut h, "Driver request A");
    assert_eq!(selected(&h, 0), ["Driver request A"]);
    assert_eq!(h.state().window.grids[0].cursor, 0x100);
    // Ctrl+click adds without moving; Ctrl+click again takes it out.
    h.get_by_label("Torque limit A").click_modifiers(Modifiers::COMMAND);
    h.run();
    assert_eq!(selected(&h, 0), ["Driver request A", "Torque limit A"]);
    assert_eq!(h.state().window.grids[0].cursor, 0x100, "Ctrl+click only selects");
    h.get_by_label("Driver request A").click_modifiers(Modifiers::COMMAND);
    h.run();
    assert_eq!(selected(&h, 0), ["Torque limit A"]);
    h.get_by_label("1 selected");
    // Ctrl+A in the list that was clicked selects every map it shows.
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    assert_eq!(selected(&h, 0).len(), 4);
    assert_eq!(selected(&h, 1).len(), 0, "the other list is its own");
    assert!(!h.state().window.grids[0].has_selection(), "the hex view did not also select all");
    click(&mut h, "Clear the selection in A");
    assert!(selected(&h, 0).is_empty());
    // The ribbon picks by mark, in the list of the side the commands are for.
    click(&mut h, "Select missing maps");
    assert_eq!(selected(&h, 0), ["Boost target A"]);
    click(&mut h, "Select differing maps");
    assert_eq!(selected(&h, 0), ["Torque limit A"]);
    click(&mut h, "Side B");
    click(&mut h, "Select missing maps");
    assert_eq!(selected(&h, 1), ["Extra B"]);
    // With the list off, the command switches it on.
    click(&mut h, "Map list");
    assert!(!h.state().window.layout.map_list);
    click(&mut h, "Select differing maps");
    h.run();
    assert!(h.state().window.layout.map_list);
    assert_eq!(selected(&h, 1), ["Torque limit B"]);
}

#[test]
fn the_transfer_buttons_open_the_box_for_the_selected_maps_or_say_why_they_are_off() {
    use crate::compare::link::Cmd;
    let dir = crate::services::extensions::tests::TempDir::new("side-lists-transfer");
    let mut h = harness();
    marked_projects(&mut h, &dir.0);
    click(&mut h, "Map list");
    // Nothing selected: both are off. B is read-only here, so A's never works.
    assert!(disabled(&h, "← Transfer to A") && disabled(&h, "Transfer to B →"));
    click(&mut h, "Driver request B");
    h.get_by_label("Torque limit B").click_modifiers(Modifiers::COMMAND);
    h.run();
    assert!(!disabled(&h, "← Transfer to A"));
    click(&mut h, "Driver request A");
    assert!(disabled(&h, "Transfer to B →"), "a read-only target is refused");
    click(&mut h, "← Transfer to A");
    let open = h.state().link.dialog.clone().expect("the box is open");
    assert_eq!((open.into, open.picks.len(), open.maps.len()), (0, 2, 2));
    assert_eq!(h.state().link.dialog_at, Some(COMPARE));
    h.get_by_label("Transfer selected maps");
    h.get_by_label_contains("2 maps, from B (Original) to A (Working copy)");
    assert!(h.state().grids.iter().all(|g| g.changes.is_empty()), "nothing is written before OK");
    #[cfg(feature = "render-tests")]
    if let Some(dir) = std::env::var_os("LT_RENDER_DIR") {
        h.hover_at(Pos2::new(4.0, 4.0));
        h.run();
        h.render().unwrap().save(std::path::Path::new(&dir).join("compare-transfer-selected.png")).unwrap();
    }
    click(&mut h, "Cancel");
    assert!(h.state().link.dialog.is_none());
    // Shift skips the box and asks the windows to carry the transfer out with the last choices.
    h.state_mut().asks.clear();
    h.get_by_label("← Transfer to A").click_modifiers(Modifiers::SHIFT);
    h.run();
    assert!(h.state().link.dialog_at.is_none(), "no box is shown");
    assert!(h.state().asks.iter().any(|a| matches!(a, Ask::Link(_, Cmd::TransferApply(0, s)) if s.values)), "{:?}", h.state().asks);
    // The status line is not in the way of the lists: the picks are the maps selected, in list order.
    assert_eq!(h.state().link.dialog.as_ref().unwrap().picks.len(), 2);
}

#[test]
fn the_side_lists_are_drawn_side_by_side_and_stacked() {
    let dir = crate::services::extensions::tests::TempDir::new("side-lists-render");
    let mut h = harness();
    marked_projects(&mut h, &dir.0);
    click(&mut h, "Map list");
    click(&mut h, "Select missing maps");
    h.get_by_label("1 selected");
    for (stacked, name) in [(false, "compare-side-lists.png"), (true, "compare-side-lists-stacked.png")] {
        if stacked {
            h.state_mut().window.layout.side_by_side = false;
            h.set_size(egui::vec2(1720.0, 900.0));
            h.run();
            h.run();
        }
        #[cfg(feature = "render-tests")]
        if let Some(dir) = std::env::var_os("LT_RENDER_DIR") {
            h.hover_at(Pos2::new(4.0, 4.0));
            h.run();
            h.render().unwrap().save(std::path::Path::new(&dir).join(name)).unwrap();
        }
        #[cfg(not(feature = "render-tests"))]
        let _ = name;
        // Nothing of the lists leaves the window.
        let screen = h.ctx.content_rect();
        for label in ["Transfer to B →", "← Transfer to A", "Close map list", "Show maps of A missing in B"] {
            let r = h.get_by_label(label).rect();
            assert!(screen.contains_rect(r), "{label} at {r:?}");
        }
    }
}

#[test]
fn clicks_select_toggle_and_extend_a_run_like_a_file_list() {
    use side_lists::select::{Click, Selection};
    let order: Vec<String> = ["a", "b", "c", "d", "e"].map(String::from).to_vec();
    let mut s = Selection::default();
    // Only a plain click takes the view to the map.
    assert!(s.click("b", Click::Plain, &order));
    assert_eq!(s.in_order(&order), ["b"]);
    assert!(!s.click("d", Click::Toggle, &order));
    assert_eq!(s.in_order(&order), ["b", "d"]);
    assert!(!s.click("b", Click::Toggle, &order));
    assert_eq!(s.in_order(&order), ["d"]);
    // Shift measures from the last click and replaces the selection with the run.
    s.click("d", Click::Plain, &order);
    s.click("b", Click::Range, &order);
    assert_eq!(s.in_order(&order), ["b", "c", "d"]);
    s.click("e", Click::Range, &order);
    assert_eq!(s.in_order(&order), ["d", "e"], "the anchor is still d");
    // An anchor the list no longer shows leaves just the map clicked.
    let narrowed: Vec<String> = ["a", "b", "e"].map(String::from).to_vec();
    s.click("b", Click::Range, &narrowed);
    assert_eq!(s.in_order(&order), ["b"]);
    s.select_all(&narrowed);
    assert_eq!((s.len(), s.contains("c")), (3, false));
    s.retain(|id| id != "a");
    assert_eq!(s.in_order(&order), ["b", "e"]);
    s.replace(["c".to_string()]);
    assert_eq!(s.in_order(&order), ["c"]);
    s.clear();
    assert_eq!(s.len(), 0);
    assert_eq!(Click::of(false, false), Click::Plain);
    assert_eq!(Click::of(true, false), Click::Toggle);
    assert_eq!(Click::of(true, true), Click::Range, "Shift wins");
}

#[test]
fn a_state_chip_keeps_the_maps_it_wants_and_the_folders_that_still_hold_one() {
    use crate::maps_ui::BrowseRow;
    let heading = |key: &str, depth: usize| BrowseRow::Heading { key: key.into(), text: key.into(), depth, count: 0, group: None };
    let map = |id: &str, depth: usize| {
        let mut m = le_core::maps::MapDef::new(id, "e", 0, 1, 1, le_core::DataMode::U8);
        m.map_id = id.into();
        BrowseRow::map(&m, depth, false, Default::default())
    };
    let rows = [
        heading("p1", 0),
        heading("f1", 1),
        map("m1", 2),
        map("m2", 2),
        heading("f2", 1),
        map("m3", 2),
        heading("p2", 0),
        map("m4", 1),
        heading("p3", 0),
    ];
    let keep = |wanted: &'static [&'static str]| side_lists::visible_rows(&rows, |id| wanted.contains(&id));
    assert_eq!(keep(&["m2"]), [0, 1, 3], "its pack and folder come with it, the others do not");
    assert_eq!(keep(&["m3", "m4"]), [0, 4, 5, 6, 7]);
    assert_eq!(keep(&["m1", "m2", "m3", "m4"]), [0, 1, 2, 3, 4, 5, 6, 7], "an empty pack goes");
    assert!(keep(&[]).is_empty());
}

/// The text painted that is exactly this, with its colour.
fn painted(h: &Harness<'static, Pair>, text: &str) -> Option<egui::Color32> {
    h.output().shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.text() == text && s.clip_rect.intersects(t.visual_bounding_rect()) => {
            Some(t.galley.job.sections[0].format.color)
        }
        _ => None,
    })
}

/// The WCAG contrast ratio of two opaque colours.
fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
    let light = |c: egui::Color32| {
        let c = egui::Rgba::from(c);
        0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn a_running_search_is_shown_in_both_layouts_and_every_theme_and_then_lines_the_panes_up() {
    for kind in crate::theme::ThemeKind::ALL {
        for side_by_side in [true, false] {
            let mut h = harness();
            crate::theme::apply_look(&h.ctx, kind, crate::theme::BODY_SIZE);
            h.state_mut().window.layout.side_by_side = side_by_side;
            h.run();
            assert_eq!(painted(&h, "searching…"), None);
            let reply = h.state_mut().link.search_waiting(CopyView::Compare);
            h.run_steps(3);
            let ink = painted(&h, "searching…").unwrap_or_else(|| panic!("not shown: {kind:?}, side by side {side_by_side}"));
            let band = crate::theme::pal().band;
            assert!(contrast(ink, band) >= 4.5, "{kind:?}: {}", contrast(ink, band));
            assert_eq!(h.state().link.offset, SHIFT as i64, "nothing moves until it is answered");
            let at = SHIFT as i64 + 32;
            reply.send(Some(vec![le_core::compare::Candidate { offset: at, score: 1.0 }])).unwrap();
            h.run_steps(3);
            assert_eq!(h.state().link.offset, at);
            assert_eq!(painted(&h, "searching…"), None);
            let cursors = h.state().window.grids.each_ref().map(|g| g.cursor as i64);
            assert_eq!(cursors[1] - cursors[0], at, "the panes follow");
        }
    }
}

#[test]
fn stepping_and_copying_in_the_compare_window_keep_the_places_found_and_the_find_lights() {
    let mut h = harness();
    // Find works out the lights once, and does not look again during the test.
    let state = h.state_mut();
    state.link.auto = true;
    state.link.debounce = std::time::Duration::ZERO;
    state.window.grids[0].jump(0x600);
    let started = std::time::Instant::now();
    h.run();
    while h.state().link.busy() {
        assert!(started.elapsed() < std::time::Duration::from_secs(120), "Find never finished");
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.run();
    }
    h.state_mut().link.debounce = std::time::Duration::from_secs(1 << 20);
    h.state_mut().link.candidates = (0..8).map(|i| le_core::compare::Candidate { offset: i * 32 + SHIFT as i64, score: 1.0 }).collect();
    let lights = |h: &mut Harness<'static, Pair>| {
        let s = h.state_mut();
        s.link.view(0, &sources(&mut s.grids, &mut s.plots)).found
    };
    let before = lights(&mut h);
    assert!(before[0][1].places > 0, "the bytes around A's cursor are found in B: {before:?}");
    let cursor = h.state().window.grids[0].cursor;
    click(&mut h, "Next difference");
    assert_ne!(h.state().window.grids[0].cursor, cursor, "it stepped");
    assert_eq!(h.state().link.candidates.len(), 8, "after a step");
    assert_eq!(lights(&mut h)[0], before[0], "after a step");
    let bytes = h.state().grids[0].image.data().to_vec();
    click(&mut h, "Copy difference to A");
    assert_ne!(h.state().grids[0].image.data(), &bytes[..], "{:?}", h.state().link.note);
    assert_eq!(h.state().link.candidates.len(), 8, "after a copy");
    assert_eq!(lights(&mut h)[0], before[0], "after a copy");
}

#[test]
fn a_search_answered_while_the_mouse_selects_in_the_compare_window_waits_for_the_copy() {
    let mut h = harness();
    click(&mut h, "Copy a selection as it is made");
    assert!(h.state().link.copying_in(CopyView::Compare));
    let reply = h.state_mut().link.search_waiting(CopyView::Compare);
    let from = Pos2::new(1250.0, 420.0);
    h.hover_at(from);
    h.run_steps(2);
    h.drag_at(from);
    h.run_steps(1);
    h.hover_at(from + egui::vec2(90.0, 0.0));
    h.run_steps(1);
    assert!(h.state().window.grids[1].is_selecting(), "the mouse draws a selection in B");
    let at = SHIFT as i64 + 32;
    reply.send(Some(vec![le_core::compare::Candidate { offset: at, score: 1.0 }])).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().link.offset, SHIFT as i64, "the answer waits for the mouse");
    let (lo, hi) = h.state().window.grids[1].selection();
    assert!(hi > lo);
    // Other bytes in A, so that the copy shows.
    let theirs = h.state().grids[1].image.data()[lo..=hi].to_vec();
    let place = lo - SHIFT..hi + 1 - SHIFT;
    h.drop_at(from + egui::vec2(90.0, 0.0));
    h.run_steps(3);
    let patches: Vec<_> = h.state().grids[0].changes.undo_label().into_iter().collect();
    assert_eq!(h.state().grids[0].image.data()[place], theirs[..], "copied where it was shown: {patches:?}");
    assert_eq!(h.state().link.offset, at, "the answer is used after the copy");
}

/// One byte of side A changed, as an edit of its project window.
fn edit_a(h: &mut Harness<'static, Pair>, at: usize, value: u8) {
    let g = &mut h.state_mut().grids[0];
    let before = vec![g.image.data()[at]];
    g.commit(le_core::edit::Proposal {
        label: "edit".into(),
        patches: vec![le_core::edit::Patch { offset: at, before, after: vec![value] }],
        cells: 1,
        clamped: 0,
        merge_key: None,
    });
    h.run();
}

fn images(h: &Harness<'_, Pair>) -> [Vec<u8>; 2] {
    h.state().grids.each_ref().map(|g| g.image.data().to_vec())
}

#[test]
fn ctrl_z_in_the_go_to_field_leaves_the_project_edits_alone() {
    let mut h = harness();
    edit_a(&mut h, 0x40, 0xEE);
    let edited = images(&h);
    h.get_by_label("Go to address").focus();
    h.run();
    h.get_by_label("Go to address").type_text("40");
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(images(&h) == edited, "the key was the field's");
    h.key_press(Key::Escape);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_ne!(images(&h)[0], edited[0], "with no field focused, Ctrl+Z still undoes");
}

#[test]
fn ctrl_shift_z_redoes_in_the_compare_window() {
    let mut h = harness();
    edit_a(&mut h, 0x40, 0xEE);
    edit_a(&mut h, 0x41, 0xEF);
    let edited = images(&h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_ne!(images(&h)[0], edited[0]);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    h.run();
    assert!(images(&h) == edited, "both edits are back");
}

#[test]
fn a_pause_is_one_for_a_project_window_and_its_pane() {
    let mut window = CompareWindow::default();
    let mut grid = HexGrid::new(Image::new(vec![0; 16]));
    let mut plot = Plot2D::default();
    grid.image.write(3, &[1]);
    window.sync(0, &grid, &plot);
    assert_eq!(window.grid(0).diffs().runs(), &[3..4]);
    // Paused in the project window: the pane shows no differences either, and can say why.
    grid.ask_reference_pause(true);
    window.sync(0, &grid, &plot);
    assert!(window.grid(0).image.reference_paused());
    assert!(window.grid(0).diffs().is_empty());
    // Shown again from the pane, by its key or its ribbon: the project window follows.
    window.grid(0).ask_reference_pause(false);
    let mut pane = Pane { grid: &mut grid, plot: &mut plot, title: "A".into(), writable: true, hovered: false };
    assert!(window.pass_edits(0, &mut pane).is_none());
    assert!(!grid.image.reference_paused());
    window.sync(0, &grid, &plot);
    assert_eq!(window.grid(0).diffs().runs(), &[3..4]);
}
