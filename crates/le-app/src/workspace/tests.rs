use super::*;
use crate::theme;
use egui_kittest::{Harness, kittest::Queryable};

#[cfg(feature = "render-tests")]
mod colours;
mod welcome;

fn editor(id: u64, project: &str, version: &str) -> OpenEditor {
    OpenEditor {
        id,
        colour: crate::chrome::WindowColour(id.saturating_sub(1) as usize),
        root: PathBuf::from(format!("C:/Projects/{project}.ltproj")),
        project: project.to_owned(),
        version_id: format!("v{id}"),
        version: version.to_owned(),
        dirty: id == 2,
        writable: id != 3,
        sync: false,
        row_filter_active: false,
        sync_offset: 0,
        offset: id as usize * 256,
    }
}

fn add_version_trees(workspace: &mut Workspace) {
    let version = |id: &str, name: &str, depth| WorkspaceVersion {
        depth,
        id: id.to_owned(),
        name: name.to_owned(),
        original: depth == 0,
        draft: false,
    };
    workspace.trees.insert(
        workspace.editors[0].root.clone(),
        vec![
            version("v1", "Original", 0),
            version("v2", "Stage 1", 1),
            WorkspaceVersion { draft: true, ..version("v4", "Road test", 2) },
            version("v5", "Economy", 1),
        ],
    );
    workspace.trees.insert(workspace.editors[1].root.clone(), vec![version("v4", "Factory", 0), version("v3", "Track", 1)]);
}

fn harness(page: Page, width: f32, kind: theme::ThemeKind) -> Harness<'static, EditorWindow> {
    let mut app = crate::tests::app(&egui::Context::default());
    app.screen = Screen::Start;
    app.settings.theme = kind;
    app.workspace.enabled = true;
    app.workspace.page = page;
    app.workspace.editors = vec![editor(1, "Golf GTI", "Original"), editor(3, "Leon Cupra", "Track"), editor(2, "Golf GTI", "Stage 1")];
    crate::test_harness()
        .with_size([width, 720.])
        .with_context_setup(move |ctx| {
            theme::apply(ctx);
            theme::apply_look(ctx, kind, theme::BODY_SIZE);
        })
        .build_ui_state(|ui, app: &mut EditorWindow| app.frame(ui, None), app)
}

#[test]
fn workspace_pages_are_usable_before_opening_a_project() {
    let mut h = harness(Page::OpenProjects, 1024., theme::ThemeKind::Light);
    h.state_mut().workspace.editors.clear();
    h.run();
    h.get_by_label("Browse projects").click();
    h.run();
    assert!(h.state().screen.browsing());
    h.get_by_label("New project…");
    for (tab, control) in
        [("Settings", "Reopen the last project on startup"), ("Plugins", "Install package…"), ("Help", "Exit LlandowEditor")]
    {
        h.get_by_role_and_label(egui::Role::Tab, tab).click();
        h.run();
        h.get_by_label(control);
        assert!(h.state().project.is_none());
        assert!(!h.state().shell.prefs.open && !h.state().plugins.open);
    }
    h.get_by_label("Exit LlandowEditor").click();
    h.run();
    assert_eq!(h.state().asks, [Ask::Exit]);
}

#[test]
fn standalone_file_has_window_controls_without_a_project_or_version_tree() {
    let mut h = harness(Page::OpenProjects, 640., theme::ThemeKind::Light);
    let workspace = &mut h.state_mut().workspace;
    workspace.editors.clear();
    workspace.files.push(OpenFile { id: 9, colour: crate::chrome::WindowColour(0), source: "C:/Reads/stock.bin".into(), dirty: true });
    h.run();
    h.get_by_label("stock.bin");
    h.get_by_label("Modified in memory");
    h.get_by_label("1 editor open");
    h.get_by_label("1 modified");
    assert!(h.query_by_label("No hex windows open").is_none());
    assert!(h.query_by_label("Close project").is_none());
    assert!(h.query_by_label("Compare selected").is_none());
    h.get_by_label("Show").click();
    h.run();
    h.get_by_label("Close editor").click();
    h.run();
    assert_eq!(h.state().asks, [Ask::ShowEditor(9), Ask::CloseEditor(9)]);
}

#[test]
fn recent_projects_preserves_order_and_opens_external_paths_without_an_index() {
    let dir = crate::services::extensions::tests::TempDir::new("workspace-recent");
    let external = dir.0.join("Zulu remap.ltproj");
    let other = dir.0.join("Alpha original.ltproj");
    for path in [&external, &other] {
        std::fs::create_dir(path).unwrap();
    }
    let mut h = harness(Page::Projects, 920., theme::ThemeKind::Light);
    h.state_mut().settings.projects_root = None;
    h.state_mut().settings.recent = vec![external.clone(), other.clone(), dir.0.join("Missing.ltproj")];
    h.run();
    h.get_by_label("Recent projects").click();
    h.run();
    assert!(h.get_by_label("Zulu remap").rect().top() < h.get_by_label("Alpha original").rect().top());
    h.get_by_label("Missing").click();
    h.run();
    assert!(h.state().asks.is_empty());
    assert_eq!(h.state().settings.recent, [external.clone(), other]);
    h.get_by_label("Recent projects").click();
    h.run();
    h.get_by_label("Zulu remap").click();
    h.run();
    assert_eq!(h.state().asks, [Ask::NewWindow(Some(external))]);
    assert!(h.state().project.is_none());
}

#[test]
fn workspace_container_requires_services_and_opens_the_existing_extractor() {
    use crate::services::extensions::{Guarded, tests::TestAccount};
    use le_services::{ProviderState, testing::FakeServices};
    use std::sync::{Arc, Mutex};

    let mut h = harness(Page::Projects, 880., theme::ThemeKind::Dark);
    h.run();
    h.get_by_label("Import project…").click();
    h.run();
    assert!(h.query_by_label("Flash container…").is_none());
    h.key_press(egui::Key::Escape);
    h.run();
    let (_, services) = FakeServices::new().shared();
    let account = TestAccount { state: Arc::new(Mutex::new(ProviderState::Ready)), services };
    h.state().application.attach(Guarded::new(Box::new(account)), &h.ctx);
    h.run();
    h.get_by_label("Import project…").click();
    h.run();
    let open = h.get_by_label("Flash container…");
    assert!(open.rect().left() >= 0. && open.rect().right() <= 880.);
    assert!(!open.rect().intersects(h.get_by_label("LOW/HIGH chip files…").rect()));
    open.click();
    h.run();
    h.get_by_label("Choose a file…");
    assert!(h.state().tools.online.containers.open);
    assert!(h.state().project.is_none() && h.state().asks.is_empty());
}

#[test]
fn startup_preferences_and_account_requests_work_in_the_workspace() {
    let mut h = harness(Page::Settings, 980., theme::ThemeKind::Light);
    h.run();
    assert!(!h.state().settings.restore_last);
    h.get_by_label("Reopen the last project on startup").click();
    h.run();
    assert!(h.state().settings.restore_last);
    // Updates cannot be switched off: Settings reports the check and offers no choice.
    assert!(h.query_by_label("Update automatically").is_none());
    h.get_by_label_contains("Automatic updates run in release builds only.");
    h.state_mut().plugins.open_account();
    h.run();
    assert_eq!(h.state().workspace.page, Page::Plugins);
    h.get_by_label("Install package…");
    assert!(h.query_by_label("Close plugins").is_none());
    h.state_mut().shell.prefs.open_at(crate::prefs_ui::Page::Projects);
    h.run();
    assert_eq!(h.state().workspace.page, Page::Settings);
    assert_eq!(h.state().shell.prefs.page, crate::prefs_ui::Page::Projects);
}

#[test]
fn workspace_updates_the_live_theme_and_editor_keymap() {
    let mut h = harness(Page::Settings, 1100., theme::ThemeKind::Light);
    h.run();
    h.get_by_label("Dark").click();
    h.run();
    assert_eq!(h.state().settings.theme, theme::ThemeKind::Dark);
    assert!(h.ctx.global_style().visuals.dark_mode);
    h.get_by_label("Keys").click();
    h.run();
    let find = keymap::ACTIONS.iter().position(|a| *a == KeyAction::Find).unwrap();
    h.get_all_by_label("Change").nth(find).unwrap().click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::H);
    h.run();
    assert_eq!(keymap::get(&h.ctx).key_action(egui::Key::H, None, egui::Modifiers::CTRL), Some(KeyAction::Find));
    assert_eq!(*keymap::get(&h.ctx), h.state().settings.keymap());
}

#[test]
fn open_projects_targets_individual_editors_and_preserves_compare_order() {
    let mut h = harness(Page::OpenProjects, 1080., theme::ThemeKind::Dark);
    add_version_trees(&mut h.state_mut().workspace);
    h.run();
    h.get_by_label("Golf GTI");
    assert!(h.get_by_label("Stage 1").rect().top() < h.get_by_label("Leon Cupra").rect().top());
    h.get_by_label("Open · modified");
    h.get_by_label("Read-only");
    h.get_all_by_label("Show").nth(1).unwrap().click();
    h.run();
    h.get_all_by_role_and_label(egui::Role::CheckBox, SYNC_LABEL).nth(1).unwrap().click();
    h.run();
    h.get_all_by_label("Compare").nth(2).unwrap().click();
    h.run();
    h.get_all_by_label("Compare").nth(1).unwrap().click();
    h.run();
    h.get_by_label("Compare selected").click();
    h.run();
    h.get_all_by_label("Close editor").next().unwrap().click();
    h.run();
    assert_eq!(h.state().asks, [Ask::ShowEditor(2), Ask::SyncEditor(2, true), Ask::CompareEditors(3, 2), Ask::CloseEditor(1)]);
    h.state_mut().workspace.editors.retain(|d| d.id != 3);
    h.run();
    assert_eq!(h.state().workspace.pair, [2]);
    h.get_by_label("Side A");
    assert!(h.query_by_label("Leon Cupra").is_none());
}

#[test]
fn open_projects_shows_each_version_in_its_branch_and_opens_by_root_and_id() {
    let mut h = harness(Page::OpenProjects, 1150., theme::ThemeKind::Light);
    add_version_trees(&mut h.state_mut().workspace);
    h.run();
    let stage = h.get_by_label("Stage 1").rect();
    let road = h.get_by_label("Road test").rect();
    let economy = h.get_by_label("Economy").rect();
    assert!(stage.top() < road.top() && road.top() < economy.top());
    assert!(stage.left() < road.left() && stage.left() == economy.left());
    h.get_by_label("Draft available");
    assert_eq!(h.get_all_by_label("Closed").count(), 3);
    assert_eq!(h.get_all_by_label("Show").count(), 3);
    assert_eq!(h.get_all_by_role_and_label(egui::Role::Button, "Open").count(), 3);
    h.get_all_by_role_and_label(egui::Role::Button, "Open").next().unwrap().click();
    h.run();
    h.get_all_by_role_and_label(egui::Role::Button, "Open").nth(2).unwrap().click();
    h.run();
    let editors = &h.state().workspace.editors;
    assert_eq!(
        h.state().asks,
        [Ask::OpenVersion(editors[0].root.clone(), "v4".into()), Ask::OpenVersion(editors[1].root.clone(), "v4".into())]
    );
}

#[test]
fn close_project_targets_the_whole_group_without_closing_individual_editors() {
    let mut h = harness(Page::OpenProjects, 1150., theme::ThemeKind::Light);
    add_version_trees(&mut h.state_mut().workspace);
    h.run();
    assert_eq!(h.get_all_by_label("Close project").count(), 2);
    h.get_all_by_label("Close project").next().unwrap().click();
    h.run();
    assert_eq!(h.state().asks, [Ask::CloseProject(h.state().workspace.editors[0].root.clone())]);
    assert_eq!(h.get_all_by_label("Show").count(), 3);
}

#[test]
fn missing_tree_entries_keep_their_window_controls() {
    let mut h = harness(Page::OpenProjects, 1050., theme::ThemeKind::Dark);
    let workspace = &mut h.state_mut().workspace;
    add_version_trees(workspace);
    workspace.trees.remove(&workspace.editors[1].root);
    workspace.trees.get_mut(&workspace.editors[0].root).unwrap().truncate(1);
    h.run();
    h.get_by_label("Stage 1");
    h.get_by_label("Track");
    assert_eq!(h.get_all_by_label("Show").count(), 3);
    h.get_all_by_label("Close editor").nth(1).unwrap().click();
    h.run();
    assert_eq!(h.state().asks, [Ask::CloseEditor(2)]);
}

#[test]
fn wide_open_projects_lines_up_sync_and_offsets_across_projects() {
    let mut h = harness(Page::OpenProjects, 1150., theme::ThemeKind::Light);
    let workspace = &mut h.state_mut().workspace;
    add_version_trees(workspace);
    workspace.editors[0].sync = true;
    workspace.editors[2].sync = true;
    workspace.editors[2].sync_offset = -0x12345678;
    workspace.pair = vec![2, 3];
    for width in [1150., 1024., 1400.] {
        h.set_size(vec2(width, 720.));
        h.run();
        let sync: Vec<_> = h.get_all_by_label(SYNC_LABEL).map(|c| c.rect()).collect();
        let show: Vec<_> = h.get_all_by_label("Show").map(|c| c.rect()).collect();
        let fields: Vec<_> = h.get_all_by_role_and_label(egui::Role::TextInput, "Global sync offset (hex)").map(|c| c.rect()).collect();
        assert_eq!(sync.len(), 3);
        assert_eq!(fields.len(), 2);
        assert!(sync.iter().all(|r| r.left() == sync[0].left()));
        assert_eq!(fields[0].left(), fields[1].left());
        for (i, field) in fields.iter().enumerate() {
            assert!(sync[i].right() < field.left() && field.right() < show[i].left());
            assert!(sync[i].top() < field.bottom() && field.top() < sync[i].bottom());
            assert_eq!(field.height(), show[i].height());
            assert!(field.width() >= 100.);
        }
    }
}

#[test]
fn row_filter_pause_keeps_the_workspace_offset_accessible() {
    let mut h = harness(Page::OpenProjects, 1150., theme::ThemeKind::Light);
    let workspace = &mut h.state_mut().workspace;
    workspace.editors[0].sync = true;
    workspace.editors[0].row_filter_active = true;
    workspace.editors[1].row_filter_active = true;
    for width in [1150., 450.] {
        h.set_size(vec2(width, 720.));
        h.run();
        let paused = h.get_by_label_contains("Paused by row filter").rect();
        let offset = h.get_by_label("Global sync offset (hex)").rect();
        assert!(paused.right() <= width && offset.right() <= width);
        assert!(!paused.intersects(offset));
    }
    h.get_by_label_contains("Paused by row filter").click();
    h.run();
    assert_eq!(h.state().asks, [Ask::SyncEditor(1, false)]);
}

#[test]
fn global_editor_sync_edits_only_the_selected_windows_offset() {
    let mut h = harness(Page::OpenProjects, 1150., theme::ThemeKind::Light);
    let workspace = &mut h.state_mut().workspace;
    add_version_trees(workspace);
    workspace.editors[0].sync = true;
    workspace.editors[2].sync = true;
    workspace.editors[2].sync_offset = 0x100;
    h.run();
    let fields: Vec<_> = h.get_all_by_role_and_label(egui::Role::TextInput, "Global sync offset (hex)").collect();
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[1].value().as_deref(), Some("+0x100"));
    fields[1].click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_all_by_role_and_label(egui::Role::TextInput, "Global sync offset (hex)").nth(1).unwrap().type_text("-0x80");
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().asks, [Ask::SyncOffset(2, -0x80)]);
}

#[test]
fn narrow_open_projects_keeps_every_window_control_on_screen() {
    let mut h = harness(Page::OpenProjects, 450., theme::ThemeKind::HighContrast);
    h.state_mut().workspace.editors[0].version = "Long version name ".repeat(20);
    h.state_mut().workspace.editors[1].sync = true;
    h.state_mut().workspace.editors[1].sync_offset = -0x12345678;
    h.run();
    for name in ["Show", SYNC_LABEL, "Compare", "Close editor"] {
        let controls: Vec<_> = h.get_all_by_label(name).collect();
        assert_eq!(controls.len(), 3);
        assert!(controls.iter().all(|r| r.rect().right() <= 450.), "{name} must fit");
    }
    let field = h.get_by_role_and_label(egui::Role::TextInput, "Global sync offset (hex)");
    assert!(field.rect().width() >= 100. && field.rect().right() <= 450.);
    let sync = h.get_all_by_label(SYNC_LABEL).last().unwrap().rect();
    assert!(field.rect().top() >= sync.bottom());
    h.get_by_label("Stop all sync").click();
    h.run();
    assert_eq!(h.state().asks, [Ask::SyncEditor(3, false)]);
    let workspace = &mut h.state_mut().workspace;
    add_version_trees(workspace);
    let deep = &mut workspace.trees.get_mut(&workspace.editors[0].root).unwrap()[2];
    deep.depth = 64;
    deep.name = "Long closed version name ".repeat(20);
    h.run();
    let open = h.get_all_by_role_and_label(egui::Role::Button, "Open").next().unwrap();
    assert!(open.rect().right() <= 450.);
    open.click();
    h.run();
    assert_eq!(h.state().asks[1], Ask::OpenVersion(h.state().workspace.editors[0].root.clone(), "v4".into()));
}

#[cfg(feature = "render-tests")]
#[test]
fn render_workspace_pages() {
    let Some(dir) = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from) else { return };
    for (page, name, width, kind) in [
        (Page::Projects, "projects", 1150., theme::ThemeKind::Light),
        (Page::OpenProjects, "open", 1150., theme::ThemeKind::Light),
        (Page::OpenProjects, "compact", 460., theme::ThemeKind::HighContrast),
        (Page::Settings, "settings", 1150., theme::ThemeKind::Dark),
        (Page::Plugins, "plugins", 1150., theme::ThemeKind::Light),
        (Page::Help, "help", 1150., theme::ThemeKind::Dark),
    ] {
        let mut h = harness(page, width, kind);
        let workspace = &mut h.state_mut().workspace;
        if page == Page::Projects {
            workspace.editors.clear();
        } else if page == Page::OpenProjects {
            add_version_trees(workspace);
            workspace.editors[0].sync = true;
            workspace.editors[2].sync = true;
            workspace.editors[0].offset = 0x1000;
            workspace.editors[2].offset = 0x1100;
            workspace.editors[2].sync_offset = 0x100;
            workspace.pair = vec![2, 3];
        }
        h.run();
        h.run();
        h.render().unwrap().save(dir.join(format!("workspace-{name}.png"))).unwrap();
    }
}

#[cfg(feature = "render-tests")]
#[test]
fn render_workspace_icons() {
    use egui::{Align2, FontId, Rect, pos2};
    use le_ui::ribbon::{icon, paint_icon};

    let Some(dir) = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from) else { return };
    let groups = [
        (
            "Projects and files",
            [
                (icon::PROJECT, "Projects"),
                (icon::FOLDER_OPEN, "Open folder"),
                (icon::NEW_PROJECT, "New project"),
                (icon::IMPORT_PROJECT, "Import project"),
                (icon::DUAL_CHIP, "LOW/HIGH"),
                (icon::DOCUMENT, "File"),
            ],
        ),
        (
            "Windows and versions",
            [
                (icon::WINDOWS, "Open projects"),
                (icon::NEW_WINDOW, "New window"),
                (icon::VERSIONS, "Versions"),
                (icon::DIFF, "Compare"),
                (icon::SYNC, SYNC_LABEL),
                (icon::SAVE, "Save"),
            ],
        ),
        (
            "Project details",
            [
                (icon::CAR, "Vehicle"),
                (icon::ENGINE, "Engine"),
                (icon::CHIP, "ECU"),
                (icon::PERSON, "Client"),
                (icon::EDIT, "Edit"),
                (icon::DELETE, "Delete"),
            ],
        ),
        (
            "Workspace tools",
            [
                (icon::FIND, "Search"),
                (icon::REFRESH, "Refresh"),
                (icon::COLUMNS, "Columns"),
                (icon::PLUGINS, "Plugins"),
                (icon::SETTINGS, "Settings"),
                (icon::INFO, "Help"),
            ],
        ),
    ];
    for (kind, filename) in [(theme::ThemeKind::Light, "workspace-icons.png"), (theme::ThemeKind::Dark, "workspace-icons-dark.png")] {
        let mut h = crate::test_harness()
            .with_size([960., 640.])
            .with_context_setup(move |ctx| {
                theme::apply(ctx);
                theme::apply_look(ctx, kind, theme::BODY_SIZE);
            })
            .build_ui(move |ui| {
                let p = pal();
                let painter = ui.painter();
                painter.rect_filled(ui.ctx().viewport_rect(), 0., p.surface);
                painter.text(pos2(30., 34.), Align2::LEFT_CENTER, "Workspace icons", semibold(24.), p.ink);
                painter.text(pos2(930., 34.), Align2::RIGHT_CENTER, "32 px  /  16 px", FontId::proportional(14.), p.muted);
                for (row, (title, icons)) in groups.into_iter().enumerate() {
                    let top = 68. + row as f32 * 140.;
                    painter.hline(30.0..=930.0, top, (1., p.line));
                    painter.text(pos2(30., top + 24.), Align2::LEFT_CENTER, title, semibold(16.), p.ink);
                    for (col, (glyph, label)) in icons.into_iter().enumerate() {
                        let x = 105. + col as f32 * 150.;
                        let at = pos2(x + 22., top + 72.);
                        paint_icon(ui, pos2(x - 20., at.y), glyph, 32., p.accent);
                        painter.rect_filled(Rect::from_center_size(at, vec2(28., 28.)), 6., p.accent);
                        paint_icon(ui, at, glyph, 16., p.on_accent);
                        painter.text(pos2(x, top + 109.), Align2::CENTER_CENTER, label, FontId::proportional(14.), p.ink);
                    }
                }
            });
        h.run();
        h.run();
        h.render().unwrap().save(dir.join(filename)).unwrap();
    }
}

#[cfg(feature = "render-tests")]
#[test]
fn render_workspace_database() {
    use crate::browser::{Browser, default_columns};
    use le_core::index::keys;
    use le_core::project::{Project, VersionProps};

    let Some(dir) = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from) else { return };
    let temp = tempfile::Builder::new().prefix("LT-").tempdir().unwrap();
    let root = temp.path().join("Workshop");
    let mut editors = Vec::new();
    for (i, (name, make, model, year, code, power, torque, ecu)) in [
        ("A3 Sportback", "Audi", "A3", "2016", "CRLB", "150", "340", "EDC17C64"),
        ("A4 Avant", "Audi", "A4", "2017", "DETA", "190", "400", "EDC17C74"),
        ("Golf GTI", "Volkswagen", "Golf", "2018", "CHHA", "230", "350", "Simos 18"),
        ("Golf R", "Volkswagen", "Golf", "2017", "CJXC", "300", "380", "Simos 18"),
        ("Leon Cupra", "SEAT", "Leon", "2018", "CJXC", "300", "380", "Simos 18"),
        ("Octavia vRS", "Škoda", "Octavia", "2016", "CUNA", "184", "380", "EDC17C64"),
        ("Passat Estate", "Volkswagen", "Passat", "2017", "DFGA", "150", "340", "EDC17C74"),
        ("Tiguan", "Volkswagen", "Tiguan", "2018", "DFHA", "190", "400", "EDC17C74"),
    ]
    .into_iter()
    .enumerate()
    {
        let path = root.join(format!("{name}.ltproj"));
        let bytes = if name == "Golf GTI" { le_core::synthetic_image(1 << 20, 42) } else { vec![1; 4096] };
        let mut project = Project::create(&path, name, bytes).unwrap();
        let values = [
            (keys::MAKE, make),
            (keys::VEHICLE_TYPE, "Car"),
            (keys::LICENCE_PLATE, &format!("LT{} DE{}", &year[2..], (b'A' + i as u8) as char)),
            (keys::MODEL, model),
            (keys::BUILD_YEAR, year),
            (keys::ENGINE_CODE, code),
            (keys::OUTPUT_PS, power),
            (keys::TORQUE_NM, torque),
            (keys::ECU_MODEL, ecu),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        project.set_properties(&values).unwrap();
        if name == "Golf GTI" {
            let original = project.root_version_id().to_owned();
            let stage = project.import_version(&original, 0, vec![2; 1 << 20], VersionProps::named("Stage 1")).unwrap();
            project.import_version(&stage, 0, vec![3; 1 << 20], VersionProps::named("Road test")).unwrap();
            project.import_version(&stage, 0, vec![4; 1 << 20], VersionProps::named("Track")).unwrap();
            editors.push(OpenEditor { root: path.clone(), version_id: original, ..editor(1, name, "Original") });
            editors.push(OpenEditor { root: path, version_id: stage, ..editor(2, name, "Stage 1") });
        } else if name == "Leon Cupra" {
            let original = project.root_version_id().to_owned();
            let track = project.import_version(&original, 0, vec![3; 4096], VersionProps::named("Track")).unwrap();
            editors.push(OpenEditor { root: path, version_id: track, ..editor(3, name, "Track") });
        }
    }
    // Both the browser index and editor snapshots are disposable.
    let mut browser = Browser::new(Some(root.clone()), None, default_columns(), None, false);
    browser.wait_for_refresh();
    let mut h = harness(Page::Projects, 1470., theme::ThemeKind::Light);
    h.set_size(vec2(1470., 920.));
    let app = h.state_mut();
    app.settings.projects_root = Some(root);
    app.browser = Some(browser);
    app.compare.open_projects = editors.iter().map(|d| (d.root.clone(), d.project.clone(), false)).collect();
    app.versions.open_editors.clone_from(&editors);
    app.workspace.editors = editors;
    h.run();
    h.get_by_label("Golf GTI").click();
    h.run();
    h.get_by_label("Road test").click();
    // Keep the logical window size and selection when moving to a higher-DPI display.
    for (scale, filename, dimensions) in [(1., "workspace-database.png", (1470, 920)), (1.5, "workspace-database-150.png", (2205, 1380))] {
        h.input_mut().viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(scale);
        h.run();
        h.run();
        h.get_by_label("Open in new hex window");
        let image = h.render().unwrap();
        assert_eq!(image.dimensions(), dimensions);
        image.save(dir.join(filename)).unwrap();
    }
    h.get_by_label("Stage 1").click();
    h.run();
    h.get_by_label("Go to window").click();
    h.run();
    let target = &h.state().workspace.editors[1];
    assert_eq!(h.state().asks, [Ask::OpenVersion(target.root.clone(), target.version_id.clone())]);

    let mut editor = crate::tests::app(&egui::Context::default());
    editor.session.secondary = true;
    editor.session.managed = true;
    editor.session.can_sync = true;
    editor.session.sync_position = true;
    editor.session.sync_offset = 0x100;
    editor.install_project(Project::open(&target.root).unwrap(), std::time::Instant::now(), Some(0x200), None);
    let mut hex = crate::test_harness()
        .with_size([1330., 740.])
        .with_context_setup(theme::apply)
        .build_ui_state(|ui, app: &mut EditorWindow| app.frame(ui, None), editor);
    hex.run();
    hex.run();
    hex.render().unwrap().save(dir.join("workspace-hex.png")).unwrap();
    hex.get_by_label("Project").click();
    hex.run();
    hex.run();
    hex.render().unwrap().save(dir.join("workspace-current.png")).unwrap();
}
