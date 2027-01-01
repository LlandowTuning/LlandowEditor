mod gallery;
use super::*;
use egui_kittest::kittest::Queryable;

struct T {
    chrome: Chrome,
    view: DataView,
    editor: bool,
    managed: bool,
    cmds: Vec<Cmd>,
    space_for_editor: f32,
    comparing: bool,
    read_only: bool,
    gallery: Gallery,
    plain_file: bool,
    can_detect: bool,
    no_account: bool,
    has_selection: bool,
}

fn harness(editor: bool) -> egui_kittest::Harness<'static, T> {
    egui_kittest::Harness::builder().with_size([1400.0, 600.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, t: &mut T| {
            let st = State {
                title: "Test project  ·  Reg AB12 CDE  ·  VIN TEST0000000000001  —  LlandowEditor".into(),
                editor: t.editor,
                managed: t.managed,
                sync_position: false,
                sync_offset: 0,
                can_sync: t.managed,
                availability: Availability {
                    has_project: !t.plain_file,
                    writable: !t.plain_file && !t.read_only,
                    has_selection: t.has_selection,
                    linked: t.comparing,
                    comparing: t.comparing,
                    can_detect: t.can_detect,
                    has_account: !t.no_account,
                    can_undo: true,
                    plain_hex: t.view.is_plain_hex8(),
                    previous_map: true,
                    next_map: true,
                    ..Default::default()
                },
                undo: Some("set 3 cells".into()),
                redo: None,
                view: t.view.clone(),
                right: RightPane::Ascii,
                bars_fit: false,
                shading: Default::default(),
                row_filter: false,
                steps_original_only: false,
                reference_paused: false,
                show_plot: true,
                plot_fit: false,
                split: false,
                map_list: true,
                item_summary: false,
                patches: false,
                map_manager: false,
                overview: false,
                data_inspector: false,
                history: false,
                selection: SelMode::Consecutive,
                columns: 16,
                origin: None,
                notes: vec![],
                zoom: 1.0,
                plot_all: false,
                versions: vec![
                    VersionRow {
                        id: "v1".into(),
                        name: "Original".into(),
                        created: "2026-12-01".into(),
                        original: true,
                        ..Default::default()
                    },
                    VersionRow {
                        id: "v2".into(),
                        name: "Stage 3 file".into(),
                        created: "2026-12-02".into(),
                        base: true,
                        ..Default::default()
                    },
                ],
                gallery: t.gallery.clone(),
                online_services: (!t.no_account).then(|| "Example service".into()),
            };
            let mut cmds = t.chrome.show(ui, &st);
            if t.chrome.backstage {
                cmds.extend(t.chrome.backstage(ui, &st));
            } else if t.editor && !t.comparing {
                cmds.extend(hex_toolbar(ui, &st));
            }
            t.space_for_editor = ui.available_height();
            t.cmds.extend(cmds);
        },
        T {
            chrome: Chrome { recent: vec!["C:/Projects/Golf GTI.ltproj".into()], ..Chrome::default() },
            view: DataView::default(),
            editor,
            managed: false,
            cmds: vec![],
            space_for_editor: 0.0,
            comparing: false,
            read_only: false,
            plain_file: false,
            can_detect: true,
            no_account: false,
            has_selection: true,
            gallery: Gallery::default(),
        },
    )
}

#[test]
fn read_only_disables_edits_on_all_bars_but_keeps_copy_and_map_browsing() {
    let mut h = harness(true);
    h.state_mut().read_only = true;
    h.run();
    for label in ["Quick undo", "Quick paste", "Quick save version", "Quick find maps", "Edit bytes", "Change", "Add note"] {
        h.get_by_label(label).click();
        h.run();
    }
    h.get_by_label("Maps").click();
    h.run();
    for label in ["Define map", "Import map list…"] {
        h.get_by_label(label).click();
        h.run();
    }
    assert!(h.state().cmds.is_empty(), "{:?}", h.state().cmds);
    h.get_by_label("Quick copy").click();
    h.run();
    h.get_by_label("Quick map list").click();
    h.run();
    assert_eq!(h.state().cmds, [Cmd::Copy, Cmd::MapList]);
}

#[test]
fn ordinary_files_and_empty_selections_only_disable_commands_that_need_them() {
    let mut h = harness(true);
    h.state_mut().has_selection = false;
    h.state_mut().plain_file = true;
    h.run();
    for label in ["Map list", "Quick map list", "Quick find maps", "Quick save version", "Find selection"] {
        h.get_by_label(label).click();
        h.run();
    }
    for label in ["Clear", "Save…"] {
        h.get_by_label(label).click();
        h.run();
    }
    assert!(h.state().cmds.is_empty(), "{:?}", h.state().cmds);
    h.get_by_label("Change").click();
    h.run();
    h.state_mut().has_selection = true;
    h.run();
    h.get_by_label("Save…").click();
    h.run();
    assert_eq!(h.state().cmds, [Cmd::Change, Cmd::SaveSelection]);
}

#[test]
fn column_control_steps_and_the_narrow_ribbon_keeps_its_height() {
    let mut h = harness(true);
    h.run();
    let height = h.state().space_for_editor;
    h.get_by_label("increase").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::Columns(17)));
    h.get_by_label("decrease").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::Columns(15)));
    h.set_size(egui::vec2(640.0, 600.0));
    h.run();
    h.run();
    assert!(h.state().space_for_editor >= height - 10.0);
    h.get_by_label("Quick paste");
    assert!(h.get_all_by_label("Current or original").count() >= 2);
    h.get_by_label("Scroll ribbon right").click();
    h.run();
    h.get_by_label("Scroll ribbon left");
    h.state_mut().cmds.clear();
    h.get_by_label("increase").click();
    h.run();
    assert_eq!(h.state().cmds, vec![Cmd::Columns(17)]);
}

#[test]
fn quick_actions_survive_a_narrow_window_and_collapsed_ribbon() {
    let mut h = harness(true);
    for width in [1400.0, 640.0] {
        h.set_size(egui::vec2(width, 420.0));
        h.state_mut().chrome.collapsed = width < 800.0;
        h.run();
        for (label, expected) in [
            ("Quick undo", Cmd::Undo),
            ("Quick copy", Cmd::Copy),
            ("Quick paste", Cmd::Paste),
            ("Quick find", Cmd::Find),
            ("Quick go to", Cmd::GoTo),
            ("Quick map list", Cmd::MapList),
            ("Quick find maps", Cmd::DetectMaps),
            ("Quick save version", Cmd::SaveVersion),
        ] {
            h.state_mut().cmds.clear();
            h.get_by_label(label).click();
            h.run();
            assert_eq!(h.state().cmds, vec![expected], "{label} at {width}");
        }
        h.state_mut().cmds.clear();
        h.get_by_label("Quick redo").click();
        h.run();
        assert!(h.state().cmds.is_empty());
    }
}

#[test]
fn managed_title_bar_keeps_map_browsing_without_a_provider_and_enables_scan_when_ready() {
    let mut h = harness(true);
    h.state_mut().managed = true;
    h.state_mut().chrome.collapsed = true;
    h.state_mut().can_detect = false;
    h.set_size(egui::vec2(640., 360.));
    h.run();
    let maps = h.get_by_label("Quick map list").rect();
    let find = h.get_by_label("Quick find maps").rect();
    let save = h.get_by_label("Quick save version").rect();
    assert!(maps.right() <= find.left() && find.right() <= save.left() && save.right() < h.get_by_label("Minimise").rect().left());
    h.get_by_label("Quick find maps").click();
    h.run();
    assert!(h.state().cmds.is_empty());
    h.get_by_label("Quick map list").click();
    h.run();
    assert_eq!(h.state().cmds, [Cmd::MapList]);
    h.state_mut().can_detect = true;
    h.run();
    h.get_by_label("Quick find maps").click();
    h.run();
    assert_eq!(h.state().cmds, [Cmd::MapList, Cmd::DetectMaps]);
}

#[test]
fn current_and_other_projects_and_plugins_have_distinct_actions() {
    let mut h = harness(true);
    h.run();
    for (label, actions, absent) in [
        (
            "Project",
            vec![("Import file…", Cmd::ImportFile), ("Properties", Cmd::ProjectProperties), ("Change report…", Cmd::ChangeReport)],
            "Import project",
        ),
        (
            "Other projects",
            vec![("New from a file", Cmd::NewProject), ("Import project", Cmd::ImportProject), ("New window", Cmd::NewWindow)],
            "Import file…",
        ),
        ("Maps", vec![("Find maps", Cmd::DetectMaps), ("Map manager", Cmd::MapManager)], "Manage plugins"),
        (
            "Plugins",
            vec![
                ("Manage plugins", Cmd::Plugins),
                ("Install package…", Cmd::InstallPlugin),
                ("Rescan", Cmd::RescanPlugins),
                ("Agent (MCP)", Cmd::Agent),
            ],
            "Properties",
        ),
    ] {
        h.get_by_label(label).click();
        h.run();
        h.run();
        assert!(h.query_by_label(absent).is_none());
        for (button, command) in actions {
            h.state_mut().cmds.clear();
            h.get_by_label(button).click();
            h.run();
            assert_eq!(h.state().cmds, vec![command]);
        }
    }
}

#[test]
fn the_version_menu_lists_every_version_one_under_another_with_named_actions() {
    let mut h = harness(true);
    h.run();
    h.get_by_label("Project").click();
    h.run();
    h.run();
    assert!(h.query_by_label("Stage 3 file").is_none(), "the list is in the menu");
    h.get_by_label("Working version").click();
    h.run();
    h.run();
    let a = h.get_by_label("Stage 3 file").rect();
    let b = h.get_all_by_label("Original").next().expect("the Original row").rect();
    assert!(b.top() >= a.bottom() - 0.5, "newest first, the Original under it: {a:?} {b:?}");
    assert!((a.left() - b.left()).abs() < 1.0, "in one column");
    h.get_by_label("Compare with this version, side by side: Original").click();
    h.run();
    assert_eq!(h.state().cmds, [Cmd::CompareVersion("v1".into())]);
}

#[test]
fn byte_order_is_one_button_that_swaps() {
    let mut h = harness(true);
    h.state_mut().view.mode = le_core::DataMode::U16HiLo;
    h.run();
    h.get_by_label("Hex view").click();
    h.run();
    assert!(h.query_by_label("HiLo").is_none() && h.query_by_label("LoHi").is_none(), "no separate HiLo and LoHi buttons");
    h.get_by_label("Byte order").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::HiLo(false)), "HiLo swaps to LoHi: {:?}", h.state().cmds);
    h.state_mut().view.mode = le_core::DataMode::U16LoHi;
    h.run();
    h.get_by_label("Byte order").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::HiLo(true)), "LoHi swaps to HiLo");
}

#[test]
fn current_and_original_are_one_button_that_swaps() {
    let mut h = harness(true);
    h.run();
    assert!(h.query_by_label("Current").is_none(), "no separate Current button");
    h.get_all_by_label("Current or original").next().expect("the toggle").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::Show(Show::Original)), "{:?}", h.state().cmds);
    h.state_mut().view.show = Show::Original;
    h.run();
    h.get_all_by_label("Current or original").next().unwrap().click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::Show(Show::Current)));
    // From a difference view the label reads Current, and that is what a click shows.
    for differences in [Show::Difference, Show::Percent] {
        h.state_mut().cmds.clear();
        h.state_mut().view.show = differences;
        h.run();
        h.get_all_by_label("Current or original").next().unwrap().click();
        h.run();
        assert_eq!(h.state().cmds, [Cmd::Show(Show::Current)], "{differences:?}");
    }
}

#[test]
fn editing_commands_are_on_the_hex_toolbar_and_there_is_no_home_tab() {
    let mut h = harness(true);
    h.run();
    assert!(h.query_by_label("Home").is_none(), "no Home tab");
    for name in ["Next map", "Previous map", "Edit bytes", "Next difference", "Go to", "Find", "Change", "Notes", "Add note"] {
        assert_eq!(h.get_all_by_label(name).count(), 1, "{name} once, on the toolbar");
    }
    h.get_by_label("Next map").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::Map(true)));
}

#[test]
fn ribbon_buttons_hand_back_their_commands() {
    let mut h = harness(true);
    h.run();
    h.get_by_label("Quick undo").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::Undo), "{:?}", h.state().cmds);
    assert!(h.query_by_label("Undo").is_none(), "Undo is on the title bar only");
    h.get_by_label("Hex view").click();
    h.run();
    assert_eq!(h.state().chrome.tab, Tab::View);
    h.get_by_label("Zoom out").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::ZoomOut));
    h.get_by_label("Project").click();
    h.run();
    assert_eq!(h.state().chrome.tab, Tab::Project);
    h.get_by_label("Properties").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::ProjectProperties));
    h.get_by_label("Checksums").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::Checksums));
    h.get_by_label("Saved DTC table").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::SavedDtcTable));
    h.get_by_label("Hex view").click();
    h.run();
    h.get_by_label("8-bit").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::Width(1, false)));
    // At this width the Shading group is past the right edge: the arrow brings it in.
    h.get_by_label("Scroll ribbon right").click();
    h.run();
    h.get_by_label("Fade program code").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::FadeCode));
    h.get_by_label("Split view").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::SplitView));
    h.get_by_label("Overview").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::Overview));
    assert!(h.query_by_label("Selection").is_none(), "selection commands are on the Hex view tab");
    h.get_by_label("Rectangle").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::SelectionMode(SelMode::Rectangle)));
}

#[test]
fn the_compare_tab_starts_and_ends_a_comparison() {
    let mut h = harness(true);
    h.run();
    h.get_by_label("Compare").click();
    h.run();
    assert_eq!(h.state().chrome.tab, Tab::Compare);
    // Not comparing: only "Compare with…" does anything.
    h.get_by_label("Stop comparing").click();
    h.run();
    assert!(h.state().cmds.is_empty(), "{:?}", h.state().cmds);
    h.get_by_label("Compare with…").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::CompareWith));
    h.state_mut().comparing = true;
    h.run();
    for (label, cmd) in [("Compare window", Cmd::CompareWindow), ("Compare maps", Cmd::CompareMaps), ("Stop comparing", Cmd::StopComparing)]
    {
        h.get_by_label(label).click();
        h.run();
        assert!(h.state().cmds.contains(&cmd), "{label}");
    }
}

#[test]
fn file_opens_the_backstage_and_its_items_close_it() {
    let mut h = harness(true);
    h.run();
    h.get_by_label("File").click();
    h.run();
    assert!(h.state().chrome.backstage);
    h.get_by_label("Projects").click();
    h.run();
    assert!(!h.state().chrome.backstage);
    assert!(h.state().cmds.contains(&Cmd::Projects));
    // A recent project opens from the backstage.
    h.get_by_label("File").click();
    h.run();
    h.get_by_label("Golf GTI").click();
    h.run();
    assert!(h.state().cmds.contains(&Cmd::OpenRecent("C:/Projects/Golf GTI.ltproj".into())));
}

/// Hand-painted controls of each bar, by accessible name: a quick action on
/// the title bar, a cell width and a small command on the ribbon, and a tool
/// on the bar below the hex view.
const SIZED: [&str; 4] = ["Quick paste", "Float", "Signed", "Edit bytes"];

#[test]
fn the_title_bar_ribbon_and_hex_toolbar_follow_the_text_size() {
    let mut h = harness(true);
    h.run();
    let normal = SIZED.map(|name| h.get_by_label(name).rect().size());
    let room = h.state().space_for_editor;
    crate::theme::apply_look(&h.ctx, crate::theme::ThemeKind::Light, 18.0);
    h.run();
    h.run();
    for (name, before) in SIZED.into_iter().zip(normal) {
        let now = h.get_by_label(name).rect().size();
        assert!((now.y / before.y - 18.0 / crate::theme::BODY_SIZE).abs() < 0.04, "{name}: {before:?} became {now:?}");
        assert!(now.x > before.x * 1.2, "{name}: {before:?} became {now:?}");
    }
    assert!(h.state().space_for_editor < room - 20.0, "the bars take the room their larger text needs");
    // Every command is still there, and still answers.
    h.state_mut().cmds.clear();
    h.get_by_label("Float").click();
    h.run();
    assert_eq!(h.state().cmds, vec![Cmd::Width(4, true)]);
    h.get_by_label("Maps").click();
    h.run();
    h.get_by_label("Find maps");
}

/// The same window at a large and at a small Text size.
#[cfg(feature = "render-tests")]
#[test]
fn render_the_ribbon_at_other_text_sizes() {
    let out = std::env::var_os("LT_RENDER_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    for (body, file) in [(18.0, "ribbon-text-18"), (10.0, "ribbon-text-10")] {
        let mut h = harness(true);
        crate::theme::apply_look(&h.ctx, crate::theme::ThemeKind::Light, body);
        h.run();
        h.run();
        h.render().expect("a graphics adapter").save(out.join(format!("{file}.png"))).unwrap();
        h.get_by_label("Project").click();
        h.run();
        h.run();
        h.render().expect("a graphics adapter").save(out.join(format!("{file}-project.png"))).unwrap();
    }
}

/// Draws the title bar, tabs and ribbon, open on two tabs and folded, to
/// PNGs in `LT_RENDER_DIR` (the temp folder otherwise).
#[cfg(feature = "render-tests")]
#[test]
fn render_the_ribbon_tabs() {
    let out = std::env::var_os("LT_RENDER_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let mut h = harness(true);
    h.run();
    h.render().expect("a graphics adapter").save(out.join("ribbon-tabs-hex-view.png")).unwrap();
    for (tab, file) in [("Project", "current"), ("Other projects", "other"), ("Plugins", "plugins"), ("Help", "help")] {
        h.get_by_label(tab).click();
        h.run();
        h.run();
        h.render().expect("a graphics adapter").save(out.join(format!("ribbon-tabs-{file}.png"))).unwrap();
    }
    h.get_by_label("Hex view").click();
    h.run();
    h.set_size(egui::vec2(640.0, 360.0));
    h.run();
    h.run();
    h.render().expect("a graphics adapter").save(out.join("ribbon-narrow.png")).unwrap();
    h.get_by_label("Scroll ribbon right").click();
    h.run();
    h.render().expect("a graphics adapter").save(out.join("ribbon-narrow-layout.png")).unwrap();
    h.set_size(egui::vec2(1400.0, 600.0));
    h.run();
    h.get_by_label("Maps").click();
    h.run();
    h.render().expect("a graphics adapter").save(out.join("ribbon-tabs-maps.png")).unwrap();
    h.get_by_label("Project").click();
    h.run();
    h.get_by_label("Working version").click();
    h.run();
    h.run();
    h.render().expect("a graphics adapter").save(out.join("ribbon-version-menu.png")).unwrap();
    h.key_press(egui::Key::Escape);
    h.run();
    h.state_mut().chrome.collapsed = true;
    h.run();
    h.render().expect("a graphics adapter").save(out.join("ribbon-tabs-folded.png")).unwrap();
}

#[test]
fn the_ribbon_folds_away_and_comes_back() {
    let mut h = harness(true);
    h.run();
    h.get_by_label("Hide the ribbon").click();
    h.run();
    assert!(h.state().chrome.collapsed);
    assert!(h.query_by_label("Zoom out").is_none(), "the ribbon is hidden");
    h.get_by_label("Hex view").click();
    h.run();
    assert!(!h.state().chrome.collapsed, "clicking the open tab brings it back");
}

#[test]
fn without_the_editor_only_the_title_bar_shows() {
    let mut h = harness(false);
    h.run();
    assert!(h.query_by_label("Close").is_some());
    assert!(h.query_by_label("File").is_none());
    assert!(h.query_by_label("Quick undo").is_none());
}

#[test]
fn managed_hex_window_can_show_the_workspace_and_toggle_position_sync() {
    let mut h = harness(true);
    h.state_mut().managed = true;
    h.run();
    h.get_by_label("Workspace").click();
    h.run();
    h.get_by_label("Hex view").click();
    h.run();
    let sync = h.get_by_label("Sync scrolling");
    assert!(sync.rect().left() - h.get_by_label("Nothing").rect().right() < 60.);
    sync.click();
    h.run();
    assert_eq!(h.state().cmds, [Cmd::Projects, Cmd::SyncPosition]);

    // The signed hex field only commits an actual value. Esc and invalid
    // text leave the current alignment alone.
    let label = "Global sync offset (hex)";
    for (input, key) in [("+0x200", egui::Key::Escape), ("not hex", egui::Key::Enter), ("-0x100", egui::Key::Enter)] {
        h.get_by_label(label).click();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.get_by_label(label).type_text(input);
        h.run();
        h.key_press(key);
        h.run();
    }
    assert_eq!(h.state().cmds, [Cmd::Projects, Cmd::SyncPosition, Cmd::SyncOffset(-0x100)]);
}

#[test]
fn map_list_import_has_one_name_and_one_home() {
    let mut h = harness(true);
    h.state_mut().managed = true;
    h.state_mut().no_account = true;
    h.run();
    h.get_by_label("Project").click();
    h.run();
    for label in ["DTC tables…", "Import definition…", "Import map list…"] {
        assert!(h.query_by_label(label).is_none(), "{label}");
    }
    h.get_by_label("Maps").click();
    h.run();
    h.get_by_label("Import map list…").click();
    h.run();
    assert_eq!(h.state().cmds, [Cmd::ImportMapList]);
}

#[test]
fn managed_ribbon_has_the_same_tabs_and_leaves_other_projects_to_workspace() {
    let mut h = harness(true);
    h.state_mut().managed = true;
    h.run();
    for label in ["Current project", "Other projects", "File"] {
        assert!(h.query_by_label(label).is_none(), "{label}");
    }
    h.get_by_label("Project").click();
    h.run();
    for label in ["Import file…", "Export file…", "Save version", "Close editor", "Checksums", "Memory explorer…"] {
        h.get_by_label(label);
    }
    h.get_by_label("Plugins").click();
    h.run();
    for label in ["Manage plugins", "Install package…", "Rescan", "Find maps"] {
        assert!(h.query_by_label(label).is_none(), "{label}");
    }
    h.get_by_label("Identify locally");
    h.get_by_label("Agent (MCP)");
    h.get_by_label("Compare").click();
    h.run();
    h.get_by_label("Compare with…");
    h.get_by_label("Help").click();
    h.run();
    for (label, cmd) in [("Command palette", Cmd::Palette), ("Shortcuts", Cmd::Shortcuts), ("Preferences…", Cmd::Preferences)] {
        h.get_by_label(label).click();
        h.run();
        assert!(h.state().cmds.contains(&cmd), "{label}");
    }
}

#[test]
fn managed_version_menu_opens_a_separate_editor_without_switching() {
    let mut h = harness(true);
    h.state_mut().managed = true;
    h.run();
    h.get_by_label("Project").click();
    h.run();
    assert!(!h.state().chrome.backstage);
    h.get_by_label("Working version").click();
    h.run();
    h.run();
    h.get_by_label("Open or show in a hex window: Original").click();
    h.run();
    assert_eq!(h.state().cmds, [Cmd::OpenVersionWindow("v1".into())]);
}
