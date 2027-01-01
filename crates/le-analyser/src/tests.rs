use super::*;
use egui_kittest::kittest::Queryable;

#[test]
fn editor_pipe_tracks_playback_gaps_and_cell_visits() {
    let (peer, child) = test_links().unwrap();
    let mut app = App::isolated(Some(child));
    let (log, mut map) = demo::example();
    map.key = "test/1/pack/rpm".into();
    map.revision = "test-revision".into();
    app.prefs.bindings.entry(map.key.clone()).or_default().demo(&log);
    app.replace(log);
    peer.send(ToAnalyser::Map(map.clone())).unwrap();
    let exchange = |app: &mut App, ready: &dyn Fn(&Overlay) -> bool| {
        for _ in 0..500 {
            app.editor();
            app.update_maps(false);
            while let Some(event) = peer.poll() {
                if let FromAnalyser::Overlay(o) = event
                    && ready(&o)
                {
                    return o;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("No matching overlay received")
    };
    let o = exchange(&mut app, &|o| !o.dwell.is_empty());
    assert_eq!(o.revision, map.revision);
    assert!((o.dwell.iter().sum::<f64>() - 23.1).abs() < 0.001);
    peer.send(ToAnalyser::Transport(Transport::Next)).unwrap();
    let peak = exchange(&mut app, &|o| !o.trail.is_empty()).point.unwrap();
    assert_eq!(app.cursor, 6.);
    app.seek(10.);
    assert!(exchange(&mut app, &|o| o.point.is_none()).trail.is_empty());
    peer.send(ToAnalyser::Visit { key: map.key, row: peak.row.round() as usize, col: peak.col.round() as usize }).unwrap();
    let next = exchange(&mut app, &|o| o.point.is_some()).point.unwrap();
    assert_eq!((next.col.round(), next.row.round()), (peak.col.round(), peak.row.round()));
    drop(peer);
    for _ in 0..500 {
        app.editor();
        if app.link.is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.maps.is_empty() && app.link.is_none());
}

fn fixture() -> App {
    let mut app = App::isolated(None);
    app.prefs.appearance = Some(Appearance::default());
    app.example();
    for _ in 0..500 {
        app.update_maps(false);
        if !app.maps[0].busy() {
            return app;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("No coverage for example")
}

#[test]
fn a_linked_window_tracks_the_editor_appearance_without_changing_its_preferences() {
    let (peer, child) = test_links().unwrap();
    let mut app = App::isolated(Some(child));
    let standalone = Appearance { theme: ThemeKind::Dark, font_size: 14. };
    app.prefs.appearance = Some(standalone);
    let ctx = egui::Context::default();
    ui::style(&ctx);
    for theme in [ThemeKind::HighContrast, ThemeKind::Light, ThemeKind::Dark] {
        peer.send(ToAnalyser::Appearance { theme: theme.label().into(), font_size: 18. }).unwrap();
        for _ in 0..300 {
            app.editor();
            app.apply_appearance(&ctx);
            if le_ui::theme::kind() == theme && ctx.global_style().text_styles[&egui::TextStyle::Body].size == 18. {
                break;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        assert_eq!(le_ui::theme::kind(), theme);
        assert_eq!(ctx.global_style().visuals.panel_fill, theme.palette().face);
        assert_eq!(ctx.global_style().text_styles[&egui::TextStyle::Body].size, 18.);
    }
    app.link = None;
    app.apply_appearance(&ctx);
    assert_eq!(app.prefs.appearance, Some(standalone));
    assert_eq!(ctx.global_style().text_styles[&egui::TextStyle::Body].size, 14.);
}

#[test]
fn ribbon_and_file_view_work_in_a_narrow_window() {
    let mut h = crate::test_harness()
        .with_size([890., 600.])
        .with_context_setup(ui::style)
        .build_ui_state(|ui, app: &mut App| app.draw(ui), fixture());
    h.run();
    for label in ["Hide the ribbon", "Show the ribbon", "File", "Back", "View", "Preferences"] {
        h.get_by_label(label).click();
        h.run();
    }
    for appearance in ThemeKind::ALL {
        h.get_by_label(appearance.label());
    }
}

#[test]
fn repainting_the_scrubber_preserves_submillisecond_playback_and_live_following() {
    let mut app = fixture();
    app.playing = true;
    app.cursor = 1.023456789;
    let mut h =
        crate::test_harness().with_size([1340., 835.]).with_context_setup(ui::style).build_ui_state(|ui, app: &mut App| app.draw(ui), app);
    h.run();
    assert!(h.state().playing);
    assert_eq!(h.state().cursor, 1.023456789);
    h.state_mut().playing = false;
    h.state_mut().following = true;
    h.state_mut().cursor = 2.138400123;
    h.run();
    assert!(h.state().following);
    assert_eq!(h.state().cursor, 2.138400123);
}

#[test]
fn transport_skips_the_current_mark_and_stops_at_the_ends() {
    let mut app = App::isolated(None);
    app.replace(demo::example().0);
    let end = app.end();
    for (cursor, command, expected) in [
        (0., Transport::Previous, 0.),
        (0., Transport::Next, 6.),
        (6., Transport::Next, 18.),
        (5.9995, Transport::Next, 18.),
        (6.002, Transport::Previous, 6.),
        (18., Transport::Previous, 6.),
        (18.0005, Transport::Previous, 6.),
        (17.998, Transport::Next, 18.),
        (end, Transport::Previous, 18.),
        (end, Transport::Next, end),
    ] {
        app.cursor = cursor;
        app.playing = true;
        app.apply_transport(command);
        assert_eq!(app.cursor, expected, "{command:?} from {cursor}");
        assert_eq!(app.playing, cursor == expected, "only a successful seek pauses playback");
    }
}

#[test]
fn transport_toggle_restarts_at_the_end_and_live_requires_a_source() {
    let mut app = App::isolated(None);
    app.apply_transport(Transport::Toggle);
    assert!(!app.playing);
    app.replace(demo::example().0);
    app.cursor = app.end();
    app.apply_transport(Transport::Toggle);
    assert_eq!(app.cursor, 0.);
    assert!(app.playing);
    app.apply_transport(Transport::Live);
    assert!(app.playing && !app.following);
    app.apply_transport(Transport::Toggle);
    assert!(!app.playing);
    app.following = true;
    app.apply_transport(Transport::Toggle);
    assert!(!app.playing && !app.following);
}

#[test]
fn native_controls_share_a_playhead() {
    let mut h = crate::test_harness()
        .with_size([1340., 835.])
        .with_context_setup(ui::style)
        .build_ui_state(|ui, app: &mut App| app.draw(ui), fixture());
    h.run();
    h.get_by_label("Next").click();
    h.run();
    assert_eq!(h.state().cursor, 18.);
    h.get_by_label("Previous").click();
    h.run();
    assert_eq!(h.state().cursor, 6.);
    for label in ["Timeline", "XY scatter", "Statistics", "Map coverage"] {
        h.get_by_label(label).click();
        h.run();
    }
    h.get_by_label("Mean error").click();
    h.run();
    h.get_by_label("Live sources  (0)").click();
    h.run();
    h.get_by_label("Discover");
}
#[test]
fn changing_sessions_clears_simulation() {
    let mut app = fixture();
    app.replace(Log::default());
    assert!(app.visible.is_empty() && app.maps.is_empty());
    assert_eq!(app.cursor, 0.);
}
#[cfg(feature = "render-tests")]
#[test]
fn render_analyser() {
    let out = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let mut h = crate::test_harness()
        .with_size([1340., 835.])
        .with_context_setup(ui::style)
        .build_ui_state(|ui, app: &mut App| app.draw(ui), fixture());
    h.run();
    for (theme, name, size) in
        [(ThemeKind::Dark, "dark", 13.5), (ThemeKind::HighContrast, "contrast", 18.), (ThemeKind::Light, "light", 13.5)]
    {
        h.state_mut().prefs.appearance = Some(Appearance { theme, font_size: size });
        h.run();
        h.render().expect("GPU").save(out.join(format!("analyser-{name}.png"))).unwrap();
    }
    for (tab, name) in [
        ("Map coverage", "coverage"),
        ("Timeline", "timeline"),
        ("XY scatter", "scatter"),
        ("Statistics", "stats"),
        ("Live sources  (0)", "sources"),
    ] {
        h.get_by_label(tab).click();
        h.run();
        h.render().expect("GPU").save(out.join(format!("analyser-{name}.png"))).unwrap();
    }
    let mut h = crate::test_harness()
        .with_size([1140., 740.])
        .with_context_setup(ui::style)
        .build_ui_state(|ui, app: &mut App| app.draw(ui), App::isolated(None));
    h.run();
    h.render().expect("GPU").save(out.join("analyser-home.png")).unwrap();
}

#[test]
fn analysis_workflows_keep_visible_selection_and_expose_accessible_controls() {
    let mut app = fixture();
    app.view = View::Timeline;
    let mut other = app.log.as_ref().clone();
    for c in &mut other.channels {
        c.source = "Other recorder".into();
    }
    app.compare = Some(other);
    let mut h =
        crate::test_harness().with_size([1340., 835.]).with_context_setup(ui::style).build_ui_state(|ui, app: &mut App| app.draw(ui), app);
    h.run();
    let visible = h.state().visible.clone();
    h.get_by_label("Shared scale").click();
    h.run();
    h.get_by_label("Lanes").click();
    h.run();
    assert_eq!(h.state().visible, visible);
    h.state_mut().tools = true;
    h.run();
    h.get_by_label("New saved calculation").click();
    h.run();
    h.get_by_label("Add input").click();
    h.run();
    h.get_by_label("Save and use");
    h.state_mut().tools = false;
    h.state_mut().csv_options = Some(wide_export::Options::visible((1., 10.)));
    h.run();
    h.get_by_label("Export selected interval…");
    h.state_mut().csv_options = None;
    h.get_by_label("Analysis").click();
    h.run();
    h.get_by_label("Power estimate…").click();
    h.run();
    h.get_by_label("Estimate curves").click();
    h.run();
    assert_eq!(h.state().visible, visible);
}

#[test]
fn inspect_pulls_and_freeze_a_trace_without_seeking_or_losing_subscriptions() {
    let mut app = fixture();
    app.view = View::Timeline;
    let before = app.visible.clone();
    let cursor = app.cursor;
    let mut h =
        crate::test_harness().with_size([1200., 820.]).with_context_setup(ui::style).build_ui_state(|ui, app: &mut App| app.draw(ui), app);
    h.run();
    h.get_by_label("Freeze lane").click();
    h.run();
    h.get_by_label("Freeze Simulator / rpm · Engine speed [rpm]").click();
    h.run();
    h.get_by_label("Frozen lanes · 1").click();
    h.run();
    h.get_by_label("Resume all lanes").click();
    h.run();
    h.get_by_label("Overlay pulls…").click();
    h.run();
    h.get_by_label("Pin pull").click();
    h.run();
    h.get_by_label("Clear pulls");
    assert_eq!(h.state().visible, before);
    assert_eq!(h.state().cursor, cursor);
}

#[test]
fn recording_setup_exposes_calibration_and_constant_controls() {
    let mut app = fixture();
    app.tools = true;
    let mut h =
        crate::test_harness().with_size([1200., 820.]).with_context_setup(ui::style).build_ui_state(|ui, app: &mut App| app.draw(ui), app);
    h.run();
    h.get_by_label("Recording setup").click();
    h.run();
    h.get_by_label("Add constant");
    h.get_by_label("Save setup and recalculate");
}

#[test]
fn missing_preferences_start_with_defaults_and_save() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cfg").join("preferences.json");
    let (prefs, notice) = Preferences::load_from(&file);
    assert!(notice.is_none() && prefs.layouts.is_empty() && prefs.blocked.is_none());
    prefs.save_to(&file).unwrap();
    assert!(file.exists());
}

#[test]
fn valid_preferences_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("preferences.json");
    let mut prefs = Preferences { appearance: Some(Appearance::default()), ..Default::default() };
    prefs.layouts.insert("Pulls".into(), vec![]);
    prefs.save_to(&file).unwrap();
    let (loaded, notice) = Preferences::load_from(&file);
    assert!(notice.is_none() && loaded.appearance.is_some() && loaded.layouts.contains_key("Pulls"));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn unreadable_preferences_are_backed_up_before_any_save() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("preferences.json");
    let original = br#"{"layouts": {"Pulls": [ truncated"#;
    std::fs::write(&file, original).unwrap();
    let backups = || -> Vec<_> {
        let mut v: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().path()).filter(|p| p != &file).collect();
        v.sort();
        v
    };
    let (prefs, notice) = Preferences::load_from(&file);
    let first = backups();
    assert_eq!(first.len(), 1);
    let name = first[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("preferences.json.unreadable-") && name.ends_with(".bak"), "{name}");
    assert!(notice.unwrap().contains(&name));
    assert_eq!(std::fs::read(&first[0]).unwrap(), original);
    prefs.save_to(&file).unwrap();
    assert!(Preferences::load_from(&file).1.is_none());
    // A second, different damaged file gets its own backup.
    std::fs::write(&file, b"not json").unwrap();
    assert!(Preferences::load_from(&file).1.is_some());
    let second = backups();
    assert_eq!(second.len(), 2);
    assert_eq!(std::fs::read(&first[0]).unwrap(), original);
}

#[test]
fn preferences_are_not_saved_when_the_original_could_not_be_backed_up() {
    let dir = tempfile::tempdir().unwrap();
    // A directory in place of the file cannot be read, so it cannot be copied aside.
    let file = dir.path().join("preferences.json");
    std::fs::create_dir(&file).unwrap();
    std::fs::write(file.join("keep"), b"x").unwrap();
    let (prefs, notice) = Preferences::load_from(&file);
    assert!(notice.unwrap().contains("will not be saved"));
    let err = prefs.save_to(&file).unwrap_err();
    assert!(err.starts_with("Preferences not saved"), "{err}");
    assert!(file.join("keep").exists());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_test_app_saves_only_inside_its_own_temporary_folder() {
    let mut app = App::isolated(None);
    let scratch = app.scratch.as_ref().unwrap().path().to_path_buf();
    let file = app.prefs.file.clone().unwrap();
    assert!(file.starts_with(&scratch));
    assert_ne!(Some(file.clone()), Preferences::path());
    assert!(!file.exists());
    app.prefs.layouts.insert("Pulls".into(), vec![]);
    app.prefs.save().unwrap();
    assert!(file.exists());
    let (loaded, notice) = Preferences::load_from(&file);
    assert!(notice.is_none() && loaded.layouts.contains_key("Pulls"));
    // The editor's saved look is looked up beside the preferences file, so it stays inside the folder too.
    assert!(file.parent().unwrap().parent().unwrap() == scratch);
}
