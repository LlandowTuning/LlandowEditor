use super::*;
use crate::app::startup::session_start;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

#[test]
fn shortcuts_filter_by_command_and_clear_on_close() {
    let mut a = app(&egui::Context::default());
    a.shell.shortcuts_open = true;
    let mut h = crate::test_harness()
        .with_size([1000., 750.])
        .with_context_setup(theme::apply)
        .build_ui_state(|ui, a: &mut EditorWindow| a.frame(ui, None), a);
    h.run();
    h.get_by_label("Filter shortcuts").click();
    h.run();
    h.get_by_label("Filter shortcuts").type_text("address");
    h.run();
    assert_eq!(h.state().shell.shortcut_filter, "address");
    h.get_by_label("Ctrl+G");
    assert!(h.query_by_label("Ctrl+Shift+P").is_none());
    h.state_mut().shell.shortcuts_open = false;
    h.run();
    assert!(h.state().shell.shortcut_filter.is_empty());
}

/// Render the real dialogs on synthetic bytes without opening files or a native window.
#[cfg(feature = "render-tests")]
#[test]
fn render_editor_dialogs() {
    let Some(dir) = std::env::var_os("LT_RENDER_DIR").map(std::path::PathBuf::from) else { return };
    for (name, kind) in [
        ("preferences", theme::ThemeKind::Light),
        ("keys", theme::ThemeKind::Light),
        ("colours", theme::ThemeKind::Dark),
        ("shortcuts", theme::ThemeKind::Light),
        ("about", theme::ThemeKind::Light),
        ("palette", theme::ThemeKind::Dark),
        ("go", theme::ThemeKind::Light),
        ("find", theme::ThemeKind::Light),
        ("view", theme::ThemeKind::Dark),
        ("paste", theme::ThemeKind::HighContrast),
        ("change", theme::ThemeKind::Light),
    ] {
        let mut a = app(&egui::Context::default());
        a.settings.theme = kind;
        a.grid = HexGrid::new(Image::new(synthetic_image(16384, 42)));
        match name {
            "preferences" => a.shell.prefs.open_at(prefs_ui::Page::General),
            "keys" => a.shell.prefs.open_at(prefs_ui::Page::Keys),
            "colours" => a.shell.prefs.open_at(prefs_ui::Page::Colours),
            "shortcuts" => a.shell.shortcuts_open = true,
            "about" => a.shell.about.open_at(about_ui::Page::About),
            "palette" => a.shell.palette.open(),
            "go" => a.tools.goto_open = true,
            "find" => a.tools.find.open_on_selection(&mut a.grid),
            "view" => a.tools.view_props = true,
            "paste" => a.grid.start_paste("A2 3F 41 85".into()),
            "change" => a.tools.change.open(grid::ChangeTab::Set, &a.grid),
            _ => unreachable!(),
        }
        let mut h = crate::test_harness()
            .with_size([1050., 800.])
            .with_context_setup(move |ctx| {
                theme::apply(ctx);
                theme::apply_look(ctx, kind, theme::BODY_SIZE);
            })
            .build_ui_state(|ui, a: &mut EditorWindow| a.frame(ui, None), a);
        h.run();
        h.run();
        h.render().unwrap().save(dir.join(format!("editor-{name}.png"))).unwrap();
    }
}

/// A default app has no gate: the start screen is drawn, not a sign-in cover.
#[test]
fn an_app_without_a_gate_shows_the_start_screen_not_a_sign_in_cover() {
    let ctx = egui::Context::default();
    let mut a = app(&ctx);
    a.screen = Screen::Start;
    let mut h = crate::test_harness().with_size([1000.0, 700.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, app: &mut EditorWindow| {
            app.frame(ui, None);
        },
        a,
    );
    h.run();
    h.get_by_label("New project from a .bin…");
    assert!(!h.state().application.has_account());
    assert!(h.state().timing.interactive_ms.is_some(), "the start screen already accepts input");
    for cover in ["Sign in and register", "Sign in", "Register this machine", "Sign in to your account", "Retry"] {
        assert!(h.query_by_label(cover).is_none(), "{cover}");
    }
}

/// How long a test waits for work on another thread before it calls it stuck.
/// Generous, because a machine that is building at the same time is slow.
pub(crate) const PATIENCE: std::time::Duration = std::time::Duration::from_secs(120);

/// Keep drawing frames until no background job is unanswered and the window
/// stops asking for more. `Harness::run` panics after a few frames, which
/// background work on a busy machine outlasts.
#[track_caller]
pub(crate) fn settled<S>(h: &mut Harness<'_, S>) {
    let start = Instant::now();
    loop {
        // Looked at before the frames, so that they take every answer counted here.
        let answered = crate::app::background::pending_jobs() == 0;
        if h.run_ok().is_some() && answered && crate::app::background::pending_jobs() == 0 {
            return;
        }
        assert!(start.elapsed() < PATIENCE, "the window never settled");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Keep drawing frames until `ready` holds, then until the window settles.
#[track_caller]
pub(crate) fn wait_until<S>(h: &mut Harness<'_, S>, what: &str, ready: impl Fn(&Harness<'_, S>) -> bool) {
    let start = Instant::now();
    loop {
        h.step();
        if ready(h) {
            break;
        }
        assert!(start.elapsed() < PATIENCE, "never happened: {what}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    settled(h);
}

/// A late repaint can take six frames on a busy runner.
#[test]
fn the_test_harness_allows_more_than_four_frames_to_settle() {
    let mut h = crate::test_harness().build_ui_state(
        |ui, frames: &mut u32| {
            *frames += 1;
            if *frames < 8 {
                ui.ctx().request_repaint();
            }
        },
        0,
    );
    h.run();
    assert!(*h.state() >= 8);
}

/// Background work that wakes the window for more frames than `Harness::run` allows is waited for.
#[test]
fn settling_outlasts_the_frame_limit_of_the_harness() {
    let mut h = Harness::builder().with_max_steps(4).build_ui_state(
        |ui, frames: &mut u32| {
            *frames += 1;
            if *frames < 40 {
                ui.ctx().request_repaint();
            }
        },
        0,
    );
    assert!(h.run_ok().is_none(), "the limit is shorter than the work");
    settled(&mut h);
    assert!(*h.state() >= 40);
}

/// The app as it is after the launch check, with no project open.
pub(crate) fn app(ctx: &egui::Context) -> EditorWindow {
    let grid = HexGrid::new(Image::new(vec![0; 4096]));
    let mut app = EditorWindow::new(
        ctx,
        grid,
        crate::app::settings::Settings::default(),
        Timing::new(Instant::now(), true),
        crate::app::application::Application::new(None),
        crate::services::plugins::PluginsWindow::detached(),
    );
    app.screen = Screen::Editor;
    app
}

#[test]
fn the_palette_runs_a_command_as_the_ribbon_does() {
    let ctx = egui::Context::default();
    let mut h = crate::test_harness().with_size([1000.0, 700.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, app: &mut EditorWindow| {
            app.shell(ui.ctx());
        },
        app(&ctx),
    );
    h.run();
    h.key_press_modifiers(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, Key::P);
    h.run();
    h.run();
    assert!(h.state().shell.palette.open);
    h.get_by_label("Command").type_text("16-bit cells");
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert!(!h.state().shell.palette.open);
    assert_eq!(h.state().grid.view.mode, le_core::DataMode::U16HiLo);
    // A second command, picked with the mouse: the ribbon's zoom in.
    h.state_mut().shell.palette.open();
    h.run();
    h.run();
    h.get_by_label("Command").type_text("hex view zoom in");
    h.run();
    h.get_by_label("Hex view: Zoom in").click();
    h.run();
    assert_eq!(h.state().grid.zoom, grid::ZOOM_STEP);
    // A rebound key opens it too, and the old one no longer does.
    let mut map = keymap::Keymap::default();
    map.set(KeyAction::Palette, keymap::Binding::key(Key::F2)).unwrap();
    keymap::install(&h.ctx, map);
    h.key_press_modifiers(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, Key::P);
    h.run();
    assert!(!h.state().shell.palette.open);
    h.key_press(Key::F2);
    h.run();
    assert!(h.state().shell.palette.open);
}

#[test]
fn shading_commands_change_the_setting_and_the_grid_together() {
    let ctx = egui::Context::default();
    let mut a = app(&ctx);
    assert!(a.grid.shading.fade_code && a.settings.hex_shading.fade_code);
    a.run(&ctx, chrome::Cmd::FadeCode);
    assert!(!a.grid.shading.fade_code && !a.settings.hex_shading.fade_code);
    a.run(&ctx, chrome::Cmd::ShadeValues);
    assert!(a.grid.shading.shade_values && a.settings.hex_shading.shade_values);
    a.run(&ctx, chrome::Cmd::ChecksumCoverage);
    assert!(a.grid.shading.checksum_coverage && a.settings.hex_shading.checksum_coverage);
    assert!(a.grid.note.as_deref().is_some_and(|n| n.contains("kept in a project")), "a file outside a project says why nothing shows");
}

#[test]
fn the_last_project_reopens_with_its_view_at_its_cursor() {
    let dir = std::env::temp_dir().join(format!("lt-session-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bin = dir.join("ecu.bin");
    std::fs::write(&bin, (0..8192u32).map(|i| i as u8).collect::<Vec<u8>>()).unwrap();
    let root = dir.join("Session.ltproj");
    {
        let mut p = Project::create_from_file(&root, "Session", &bin).unwrap();
        let view = le_core::project::ViewSettings { data_mode: le_core::DataMode::U16LoHi, columns: 8, ..Default::default() };
        p.set_view_settings(view).unwrap();
    }
    let mut settings = crate::app::settings::Settings::default();
    settings.opened(&root);
    settings.last_cursor = 0x1234;
    assert!(session_start(&settings, None, true).1);
    // With restore enabled the project and cursor come back directly.
    settings.restore_last = true;
    let (target, start, cursor) = session_start(&settings, None, true);
    assert!(matches!(&target, Some(ProjectTarget::Open(r)) if *r == root));
    assert!(!start);
    assert_eq!(cursor, Some(0x1234));
    // A file named on the command line wins.
    assert_eq!(session_start(&settings, None, false).2, None);

    let ctx = egui::Context::default();
    let mut a = app(&ctx);
    a.settings = settings;
    a.session.pending_project = target;
    a.session.restore_cursor = cursor;
    let mut h = crate::test_harness().with_size([1000.0, 700.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, app: &mut EditorWindow| {
            if let Some(t) = app.session.pending_project.take() {
                app.load_project(t);
            }
            app.shell(ui.ctx());
            let start = app.screen == Screen::Start;
            egui::CentralPanel::default().show(ui, |ui| {
                if start {
                    if let Some(choice) = crate::app::start::show(ui, app.project_problem.as_deref(), &app.settings.recent) {
                        app.choose(choice);
                    }
                } else {
                    show_linked(ui, &mut app.grid, None);
                }
            });
        },
        a,
    );
    h.run();
    let app = h.state();
    assert_eq!(app.project.as_ref().map(|p| p.root().to_path_buf()), Some(root.clone()));
    assert_eq!(app.grid.cursor, 0x1234);
    assert_eq!(app.grid.view.mode, le_core::DataMode::U16LoHi);
    assert_eq!(app.grid.columns, 8);
    assert_eq!(app.settings.recent, vec![root.clone()]);

    // From the start window's recent list, the same project opens again.
    h.state_mut().close_project();
    h.run();
    h.get_by_label("Session").click();
    h.run();
    assert!(h.state().project.is_some());
    assert!(h.state().screen == Screen::Editor);
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A project open, File pressed, then Back: the editor comes back.
#[test]
fn back_from_the_backstage_returns_to_the_editor() {
    let dir = std::env::temp_dir().join(format!("lt-backstage-{}-{}", std::process::id(), le_core::maps::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bin = dir.join("ecu.bin");
    std::fs::write(&bin, (0..65536u32).map(|i| (i * 7) as u8).collect::<Vec<u8>>()).unwrap();
    let root = dir.join("Back.ltproj");
    drop(Project::create_from_file(&root, "Back", &bin).unwrap());
    let ctx = egui::Context::default();
    let mut a = app(&ctx);
    a.screen = Screen::Editor;
    a.session.pending_project = Some(ProjectTarget::Open(root));
    let mut h = Harness::builder().with_size([1400.0, 900.0]).with_max_steps(32).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, app: &mut EditorWindow| {
            if let Some(t) = app.session.pending_project.take() {
                app.load_project(t);
            }
            app.frame(ui, None);
        },
        a,
    );
    h.run();
    h.run();
    assert!(h.state().project.is_some());
    h.state_mut().shell.chrome.backstage = true;
    h.run();
    h.run();
    h.get_all_by_label("Back").next().unwrap().click();
    h.run();
    h.run();
    assert!(!h.state().shell.chrome.backstage);
    assert!(h.state().project.is_some(), "Back keeps the project open");

    // File > Close project lets go of it: no project, the start window
    // (no projects folder here), and the lock is free for the next opener.
    h.state_mut().shell.chrome.backstage = true;
    h.run();
    h.run();
    h.get_by_label("Close project").click();
    h.run();
    h.run();
    assert!(h.state().project.is_none());
    assert!(h.state().screen == Screen::Start);
    assert_eq!(h.state().settings.last_project, None, "not reopened at next launch");
    let reopened = Project::open(&dir.join("Back.ltproj")).unwrap();
    assert!(reopened.is_writable(), "the lock was let go");
    drop(reopened);
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dropping_csv_asks_before_any_conversion() {
    let dir = crate::services::extensions::tests::TempDir::new("csv-choice");
    let path = dir.0.join("time.csv");
    std::fs::write(&path, "time,rpm\n0.0,1600\n").unwrap();
    let mut a = app(&egui::Context::default());
    a.project = Some(Project::create(&dir.0.join("test.ltproj"), "Test", vec![0; 4096]).unwrap());
    a.drop_file(path.clone());
    let mut h = crate::test_harness()
        .with_size([1000.0, 700.0])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, app: &mut EditorWindow| app.frame(ui, None), a);
    h.run();
    h.get_by_label("Open log locally");
    h.get_by_label("Import as a map list…");
    assert_eq!(h.state().tools.csv_drop.as_ref(), Some(&path));
    h.get_by_label("Cancel").click();
    h.run();
    assert!(h.state().tools.csv_drop.is_none());
    assert!(h.state().tools.import_wizard.is_none());
    assert!(h.state().maps.problem.is_none());
    assert_eq!(h.state().project.as_ref().unwrap().versions().versions.len(), 1);
}

#[test]
fn dropped_files_go_where_their_kind_belongs() {
    let dir = std::env::temp_dir().join(format!("lt-drops-{}-{}", std::process::id(), le_core::maps::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let data: Vec<u8> = (0..65536u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    let bin = dir.join("ecu.bin");
    std::fs::write(&bin, &data).unwrap();
    let root = dir.join("Drops.ltproj");
    drop(Project::create_from_file(&root, "Drops", &bin).unwrap());
    let ctx = egui::Context::default();
    let mut a = app(&ctx);
    a.screen = Screen::Editor;
    a.session.pending_project = Some(ProjectTarget::Open(root.clone()));
    let mut h = Harness::builder().with_size([1400.0, 900.0]).with_max_steps(32).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, app: &mut EditorWindow| {
            if let Some(t) = app.session.pending_project.take() {
                app.load_project(t);
            }
            app.frame(ui, None);
        },
        a,
    );
    h.run();
    h.run();
    assert!(h.state().project.is_some());

    // A PDF is refused and says why.
    let pdf = dir.join("dyno.pdf");
    std::fs::write(&pdf, b"%PDF-1.7\n\x00\x01").unwrap();
    h.state_mut().drop_file(pdf);
    assert!(h.state().tools.import_wizard.is_none());
    assert!(h.state().versions.problem.as_deref().is_some_and(|p| p.contains("PDF")), "{:?}", h.state().versions.problem);

    // An ECU file 0x100 bytes short starts the wizard, placed by content.
    let short = dir.join("read.bin");
    let mut tuned = data[0x100..].to_vec();
    tuned[0x2000] ^= 0x55;
    std::fs::write(&short, &tuned).unwrap();
    let (service, _) = crate::flow_tests::account_for_import(h.state());
    let element = &h.state().project.as_ref().unwrap().active_element().element_id;
    let mut result = crate::flow_tests::proposal(element, tuned.clone());
    result.images[0].placements.push(le_services::project_import::Placement {
        offset: 0x100,
        same: tuned.len() - 1,
        compared: tuned.len(),
    });
    service.project_imports.lock().unwrap().push(Ok(result));
    h.state_mut().drop_file(short);
    crate::flow_tests::approve_project(&mut h);
    crate::flow_tests::until(&mut h, "placement review", |a| a.tools.import_wizard.is_some());
    assert_eq!(h.state().tools.import_wizard.as_ref().map(|w| w.offset), Some(0x100));
    h.get_by_label("Import now").click();
    h.run();
    h.run();
    let s = h.state();
    assert!(s.tools.import_wizard.is_none());
    let project = s.project.as_ref().unwrap();
    assert_eq!(project.versions().versions.len(), 2);
    let new = &project.versions().versions[1];
    assert_eq!(new.name, "read");
    assert_ne!(project.versions().working_base_version_id, new.version_id, "the working copy stays where it was");
    assert_eq!(s.compare.this_project_version(), Some(new.version_id.as_str()), "the imported version is shown beside it");
    assert!(s.asks.contains(&windows::Ask::CompareSide), "the windows are asked to show it in the compare window");

    // A project folder dropped on the window closes this one and opens it.
    let other_bin = dir.join("other.bin");
    std::fs::write(&other_bin, vec![7u8; 8192]).unwrap();
    let other = dir.join("Other.ltproj");
    drop(Project::create_from_file(&other, "Other", &other_bin).unwrap());
    h.state_mut().drop_file(other);
    h.run();
    assert_eq!(h.state().project.as_ref().map(|p| p.manifest().elements[0].length), Some(8192));
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replacing_a_project_flushes_pending_edits_and_drops_its_dialogs_and_requests() {
    let dir = crate::services::extensions::tests::TempDir::new("switch");
    let first = dir.0.join("first.ltproj");
    let second = dir.0.join("second.ltproj");
    let path = dir.0.join("import.bin");
    std::fs::write(&path, vec![7; 4096]).unwrap();
    drop(Project::create(&first, "First", vec![0; 4096]).unwrap());
    drop(Project::create(&second, "Second", vec![1; 4096]).unwrap());
    let mut a = app(&egui::Context::default());
    assert!(a.load_project(ProjectTarget::Open(first.clone())));
    a.grid.type_nibble(10);
    assert_eq!(a.grid.image.data()[0], 0xA0);
    a.tools.props.start(a.project.as_ref().unwrap());
    a.tools.export_ask = Some(crate::project::formats_io::ExportAsk::new(dir.0.join("old.bin"), le_core::formats::FileFormat::Binary));
    let (service, _) = crate::flow_tests::account_for_import(&a);
    a.start_import(path.clone());
    assert!(a.tools.incoming.is_some());
    assert_eq!(service.count("import project"), 0);
    a.tools.deferred = Some(DeferredFile::Import(path.clone()));
    a.tools.goto_open = true;
    a.tools.online.dtc.open = true;
    a.versions.import_requested = Some(path);
    a.asks.push(windows::Ask::CompareSide);

    // A failed open leaves the current project and its forms in place.
    assert!(!a.load_project(ProjectTarget::Open(dir.0.join("missing.ltproj"))));
    assert_eq!(a.project.as_ref().unwrap().root(), first);
    assert!(a.tools.props.open && a.screen == Screen::Editor);
    assert_eq!(a.project.as_ref().unwrap().working(0).unwrap()[0], 0xA0);
    a.grid.type_nibble(11);
    a.open_recent(second.clone());
    assert_eq!(a.project.as_ref().unwrap().root(), second);
    assert_eq!(a.grid.image.data()[0], 1);
    assert!(!a.tools.props.open && !a.tools.goto_open && !a.tools.online.dtc.open);
    assert!(a.tools.export_ask.is_none() && a.tools.import_wizard.is_none() && a.tools.deferred.is_none());
    assert!(a.tools.incoming.is_none());
    assert_eq!(service.count("import project"), 0);
    assert!(a.versions.import_requested.is_none() && a.asks.is_empty());
    let reopened = Project::open(&first).unwrap();
    assert!(reopened.is_writable());
    assert_eq!(reopened.working(0).unwrap()[0], 0xAB);
}

#[test]
fn switching_version_resets_byte_tools_but_keeps_the_lock_and_cursor() {
    let dir = crate::services::extensions::tests::TempDir::new("version");
    let root = dir.0.join("version.ltproj");
    let mut p = Project::create(&root, "Versions", vec![0; 4096]).unwrap();
    let base = p.versions().working_base_version_id.clone();
    let version = p.import_version(&base, 0, vec![9; 4096], le_core::project::VersionProps::named("Other")).unwrap();
    drop(p);
    let mut a = app(&egui::Context::default());
    assert!(a.load_project(ProjectTarget::Open(root)));
    a.grid.move_cursor(64, false);
    a.tools.export_ask = Some(crate::project::formats_io::ExportAsk::new(dir.0.join("old.bin"), le_core::formats::FileFormat::Binary));
    a.tools.checksums.open = true;
    a.versions.open = true;
    a.work_from_version(&version);
    assert_eq!(a.grid.image.data()[64], 9);
    assert_eq!(a.grid.cursor, 64);
    assert!(a.project.as_ref().unwrap().is_writable());
    assert!(a.versions.open && a.tools.export_ask.is_none() && !a.tools.checksums.open);
}

#[test]
fn failed_journal_blocks_close_and_drop_and_recovery_never_overwrites_a_file() {
    use std::io::Write;
    let dir = crate::services::extensions::tests::TempDir::new("journal");
    let root = dir.0.join("first.ltproj");
    let other = dir.0.join("other.ltproj");
    drop(Project::create(&root, "First", vec![0; 4096]).unwrap());
    drop(Project::create(&other, "Other", vec![9; 4096]).unwrap());
    let mut a = app(&egui::Context::default());
    assert!(a.load_project(ProjectTarget::Open(root.clone())));
    let journal = root.join("working/journal");
    std::fs::OpenOptions::new().append(true).open(journal).unwrap().write_all(b"changed elsewhere\n").unwrap();
    a.grid.type_nibble(12);
    a.drop_file(other);
    assert_eq!(a.project.as_ref().unwrap().root(), root);
    assert_eq!(a.grid.image.data()[0], 0xC0);
    assert!(a.session.recovery.is_some());
    a.close_project();
    assert!(a.project.is_some() && a.screen == Screen::Editor);
    let file = dir.0.join("recover.bin");
    crate::app::session::save_recovery(&file, a.grid.image.data()).unwrap();
    assert!(crate::app::session::save_recovery(&file, &[1, 2, 3]).is_err());
    assert_eq!(std::fs::read(file).unwrap(), a.grid.image.data());
}

#[test]
fn plugin_management_is_available_before_opening_a_project() {
    let dir = crate::services::extensions::tests::TempDir::new("start-plugins");
    let mut a = app(&egui::Context::default());
    a.screen = Screen::Start;
    a.plugins = crate::services::plugins::PluginsWindow::with_paths(dir.0.join("plugins"), None, None, le_ext::Limits::default());
    let mut h = crate::test_harness()
        .with_size([1000.0, 700.0])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, app: &mut EditorWindow| app.frame(ui, None), a);
    h.run();
    h.get_by_label("Help").click();
    h.run();
    h.get_by_label("Plugins…").click();
    h.run();
    assert!(h.state().plugins.open && h.state().screen == Screen::Start);
    assert!(h.state().project.is_none());
}

#[test]
fn preferences_opens_from_its_custom_binding() {
    let mut h = crate::test_harness().with_size([1000.0, 700.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, app: &mut EditorWindow| {
            app.shell(ui.ctx());
        },
        app(&egui::Context::default()),
    );
    let mut keys = keymap::Keymap::default();
    keys.set(KeyAction::Preferences, keymap::Binding::key(Key::F2)).unwrap();
    keymap::install(&h.ctx, keys);
    h.key_press(Key::F2);
    h.run();
    assert!(h.state().shell.prefs.open);
}

#[test]
fn failed_open_keeps_a_standalone_binary_and_the_browser_returns_to_it() {
    let dir = crate::services::extensions::tests::TempDir::new("standalone");
    let missing = dir.0.join("gone.ltproj");
    let mut a = app(&egui::Context::default());
    a.grid.move_cursor(42, false);
    assert!(!a.load_project(ProjectTarget::Open(missing.clone())));
    assert_eq!(a.screen, Screen::Editor);
    a.open_browser();
    a.open_browser();
    assert!(!a.load_project(ProjectTarget::Open(missing)));
    assert_eq!(a.screen, Screen::ProjectsOverEditor);
    assert!(a.browser.as_ref().unwrap().problem.is_some());
    assert_eq!(a.screen.dismiss_browser(), Screen::Editor);
    assert_eq!(a.grid.cursor, 42);
}

#[test]
fn reopening_the_same_version_cannot_reuse_a_previous_image_request() {
    let dir = crate::services::extensions::tests::TempDir::new("reopen");
    let root = dir.0.join("same.ltproj");
    drop(Project::create(&root, "Same", vec![0; 4096]).unwrap());
    let mut a = app(&egui::Context::default());
    assert!(a.load_project(ProjectTarget::Open(root.clone())));
    let stamp = crate::app::document::DocumentStamp::capture(&a.grid, a.project.as_ref());
    let revision = a.grid.image.revision();
    a.open_browser();
    assert!(a.load_project(ProjectTarget::Open(root.clone())));
    assert!(stamp.matches(&a.grid, a.project.as_ref()));
    a.open_browser();
    a.close_project();
    assert_eq!(a.screen.dismiss_browser(), Screen::Projects);
    assert!(a.timing.load_ms.is_none());
    assert!(a.load_project(ProjectTarget::Open(root)));
    assert_eq!(a.grid.image.revision(), revision);
    assert!(!stamp.matches(&a.grid, a.project.as_ref()));
    assert!(a.timing.load_ms.is_some());
}

#[test]
fn a_failed_view_save_retries_the_unchanged_screen_and_close_bypasses_the_delay() {
    for close in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("View.ltproj");
        let mut editor = app(&egui::Context::default());
        editor.project = Some(Project::create(&root, "Test", vec![0; 1024]).unwrap());
        let view = root.join("view.json");
        std::fs::create_dir(&view).unwrap();
        editor.grid.view.signed = true;
        editor.grid.set_columns(24);
        editor.grid.right = grid::RightPane::Bars;
        editor.show_plot = true;
        let failed_at = Instant::now();
        editor.autosave_view();
        assert!(editor.session.view_saved.is_none());
        assert!(editor.grid.note.as_deref().unwrap().contains("view not saved"));
        let retry_at = editor.session.view_retry_at.expect("a retry is scheduled");
        assert!(retry_at >= failed_at + Duration::from_secs(2), "not on the next frame");
        std::fs::remove_dir(&view).unwrap();
        // However slowly the PC got here, the next frame is inside the delay.
        editor.session.view_retry_at = Some(Instant::now() + Duration::from_secs(3600));
        editor.autosave_view();
        assert!(!view.exists(), "a frame during the delay must not write");
        if close {
            assert!(editor.flush_document());
        } else {
            editor.session.view_retry_at = Some(Instant::now() - Duration::from_secs(1));
            editor.autosave_view();
        }
        assert!(view.is_file());
        assert!(editor.session.view_retry_at.is_none());
        drop(editor);
        let mut reopened = app(&egui::Context::default());
        assert!(reopened.load_project(ProjectTarget::Open(root)));
        assert!(reopened.grid.view.signed);
        assert_eq!(reopened.grid.columns, 24);
        assert!(matches!(reopened.grid.right, grid::RightPane::Bars));
        assert!(reopened.show_plot);
    }
}

#[test]
fn the_status_bar_shows_the_selections_figures_where_they_fit() {
    let dir = crate::services::extensions::tests::TempDir::new("status-figures");
    let root = dir.0.join("Bar.ltproj");
    drop(Project::create(&root, "Bar", (0..4096u32).map(|i| i as u8).collect()).unwrap());
    let mut a = app(&egui::Context::default());
    assert!(a.load_project(ProjectTarget::Open(root)));
    a.grid.select_ranges(vec![0x10..0x14]);
    let mut h = Harness::builder()
        .with_size([1920.0, 900.0])
        .with_max_steps(32)
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, app: &mut EditorWindow| app.frame(ui, None), a);
    h.run();
    let count = "selected 4 cells, 00000010–00000013";
    let full = "selected 4 cells, 00000010–00000013, min 16, max 19, mean 17.50, sum 70";
    let label = h.get_by_label(full).rect();
    let (chip, right) = (h.get_by_label("no checksum blocks").rect(), h.get_by_label("saved").rect());
    assert!(label.right() < chip.left() && chip.right() < right.left(), "{label:?} {chip:?} {right:?}");
    // The view's factor applies at once.
    h.state_mut().grid.view.factor = 0.5;
    h.run();
    h.get_by_label("selected 4 cells, 00000010–00000013, min 8.0, max 9.5, mean 8.75, sum 35.0");
    // The figures are shown only at widths where nothing after them is pushed over
    // something else, with a note at the right edge too. Without them the bar is as it was.
    let with_figures = "selected 4 cells, 00000010–00000013, min 8.0, max 9.5, mean 8.75, sum 35.0";
    let mut shown = 0;
    for note in [None, Some("the map was left as it was: it or an axis would run off the file")] {
        for width in (1000..=1920).step_by(46) {
            h.state_mut().grid.note = note.map(str::to_owned);
            h.set_size([width as f32, 700.0].into());
            h.run();
            let Some(label) = h.query_by_label(with_figures).map(|l| l.rect()) else {
                h.get_by_label(count);
                continue;
            };
            shown += 1;
            let (chip, base, saved) = (
                h.get_by_label("no checksum blocks").rect(),
                h.get_by_label("compared with Original").rect(),
                h.get_by_label("saved").rect(),
            );
            assert!(label.right() < chip.left() && chip.right() < base.left() && base.right() < saved.left(), "{width} {note:?}");
            assert!(saved.right() <= width as f32, "{width} {note:?}: {saved:?}");
            if let Some(note) = note {
                // The note keeps a readable length beside them.
                let note = h.get_by_label(note).rect();
                assert!(base.right() < note.left() && note.width() > 150.0, "{width}: {note:?}");
            }
        }
    }
    assert!(shown > 0, "the widest windows have the room");
    // A window without the room keeps the count, and the figures under the mouse.
    h.state_mut().grid.note = None;
    h.set_size([1000.0, 700.0].into());
    h.run();
    h.get_by_label(count).hover();
    h.run();
    h.get_by_label_contains("Unscaled sum 70\n8-bit sum of bytes 46h\n16-bit sum of bytes 0046h");
}
