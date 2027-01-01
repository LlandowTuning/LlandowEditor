use super::{RECENT, Settings};
use crate::theme::Colours;
use eframe::egui::Color32;

/// `bytes` read as a file of the current version, which only `save_to` stamps.
fn read(bytes: &[u8]) -> Settings {
    match serde_json::from_slice(bytes) {
        Ok(v) => Settings::from_bytes(le_core::userfile::stamped(v, super::SETTINGS_VERSION).to_string().as_bytes()),
        Err(_) => Settings::from_bytes(bytes),
    }
}

#[test]
fn update_checks_are_not_a_setting_and_unknown_keys_are_read_past() {
    let old = read(br#"{"restoreLast":true,"updateAutomatically":false,"settingsWereUnreadable":true}"#);
    assert_eq!(old, Settings { restore_last: true, ..Default::default() });
    let saved = String::from_utf8(serde_json::to_vec(&old).unwrap()).unwrap();
    assert!(!saved.contains("updateAutomatically") && !saved.contains("settingsWereUnreadable"), "{saved}");
}

#[test]
fn unreadable_settings_are_the_defaults_and_the_file_is_kept() {
    assert!(!Settings::default().unreadable_now);
    assert!(!read(br#"{"restoreLast":true}"#).unreadable_now);
    // Damage of any kind: not JSON, cut short, not an object, or a field of the wrong kind.
    for junk in ["", "not json", r#"{"restoreLast":tr"#, "[false]", r#"{"fontSize":"oops"}"#] {
        let s = read(junk.as_bytes());
        assert!(s.unreadable_now, "{junk:?}");
        assert_eq!(Settings { unreadable_now: false, ..s }, Settings::default(), "{junk:?}");
    }

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let damaged = br#"{"restoreLast":true,"theme":"#;
    std::fs::write(&file, damaged).unwrap();
    let loaded = read(&std::fs::read(&file).unwrap());
    loaded.save_to(&file).unwrap();
    loaded.save_to(&file).unwrap();
    let kept = le_core::userfile::unreadable_path(&file, damaged);
    assert_eq!(std::fs::read(kept).unwrap(), damaged);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2, "one copy, and the new file");
    let back = read(&std::fs::read(&file).unwrap());
    assert!(!back.unreadable_now, "the start screen says so once: the saved file is readable again");
    assert_eq!(back, Settings::default());

    // An object with a field of the wrong kind is kept as well.
    let wrong = br#"{"fontSize":"oops","keys":{"a":["Ctrl+A"]}}"#;
    std::fs::write(&file, wrong).unwrap();
    Settings::default().save_to(&file).unwrap();
    assert_eq!(std::fs::read(le_core::userfile::unreadable_path(&file, wrong)).unwrap(), wrong);
}

#[test]
fn colours_survive_a_save_and_load() {
    let mut s = Settings { projects_root: Some("C:/Projects".into()), descending: true, ..Default::default() };
    let mut c = Colours::LIGHT;
    c.changed = Color32::from_rgb(1, 2, 3);
    c.selection = Color32::from_rgba_unmultiplied(9, 8, 7, 100);
    c.ov_code = Color32::from_rgb(4, 5, 6);
    s.colours = crate::theme::UserColours::from_diff(&c, &Colours::LIGHT);
    s.theme = crate::theme::ThemeKind::Dark;
    s.keys.insert("find".into(), vec!["Ctrl+H".into()]);
    s.opened(std::path::Path::new("C:/Projects/a.ltproj"));
    s.last_cursor = 0x1234;
    s.overview_open = true;
    s.overview_bytes_per_px = Some(512);
    s.data_inspector_open = true;
    s.compare.side_by_side = true;
    s.compare.views = [super::PaneView::Hex, super::PaneView::Plot];
    s.compare.strip_height = [90.0, 200.0];
    let bytes = serde_json::to_vec_pretty(&s).unwrap();
    assert_eq!(read(&bytes), s);
}

#[test]
fn hex_shading_has_defaults_and_survives_a_save() {
    let old = read(br#"{"descending":true}"#);
    assert_eq!(old.hex_shading, crate::grid::HexShading::default());
    assert!(old.hex_shading.fade_code);
    let mut s = old;
    s.hex_shading.fade_code = false;
    let bytes = serde_json::to_vec(&s).unwrap();
    assert_eq!(read(&bytes), s);
    // A value that does not read costs only these switches.
    let odd = read(br#"{"descending":true,"hexShading":{"fadeCode":"maybe"}}"#);
    assert!(odd.descending && odd.hex_shading.fade_code && !odd.unreadable_now);
}

#[test]
fn the_check_after_an_edit_is_on_unless_switched_off_and_is_kept() {
    assert!(read(br#"{"descending":true}"#).checksum_auto_check, "on for settings saved before the switch existed");
    let s = Settings { checksum_auto_check: false, ..Default::default() };
    let text = serde_json::to_string(&s).unwrap();
    assert!(text.contains("\"checksumAutoCheck\":false"), "{text}");
    assert!(!serde_json::from_str::<Settings>(&text).unwrap().checksum_auto_check);
}

#[test]
fn reporting_permissions_are_independent_and_old_consent_does_not_authorise_fingerprints() {
    let prior = read(br#"{"sendCrashReports":true}"#);
    assert!(!prior.send_crash_reports && !prior.share_usage);
    let usage = read(br#"{"shareUsage":true}"#);
    assert!(usage.share_usage && !usage.send_crash_reports);
    let crash = read(br#"{"sendCrashReportsWithFingerprint":true}"#);
    assert!(crash.send_crash_reports && !crash.share_usage);
}

#[test]
fn missing_or_bad_colours_take_the_defaults() {
    // Settings without colours.
    let old = read(br#"{"projectsRoot":"C:/P","descending":true}"#);
    assert_eq!(old.colours.over(Colours::LIGHT), Colours::LIGHT);
    assert!(old.descending);
    assert_eq!(old.zoom, 1.0);
    assert_eq!(old.big_step, 100);
    // A bad entry costs only that entry; a bad block costs only the colours.
    let bad = read(br##"{"descending":true,"colours":{"hit":"#010203","map":"blue"}}"##);
    assert_eq!(bad.colours.over(Colours::LIGHT).hit, Color32::from_rgb(1, 2, 3));
    assert_eq!(bad.colours.over(Colours::LIGHT).map, Colours::LIGHT.map);
    assert!(bad.descending);
    // An unknown pane view reads as hex with the 2D strip.
    let odd = read(br#"{"descending":true,"compare":{"views":["hex","sideways"]}}"#);
    assert_eq!(odd.compare.views, [super::PaneView::Hex, super::PaneView::Both]);
    assert!(odd.descending);
    let worse = read(br#"{"descending":true,"colours":17}"#);
    assert_eq!(worse.colours.over(Colours::LIGHT), Colours::LIGHT);
    assert!(worse.descending);
    // Nonsense sizes fall back.
    let odd = read(br#"{"fontSize":900,"zoom":-1,"newWidth":3,"step":0}"#);
    assert_eq!((odd.font_size, odd.zoom, odd.new_width, odd.step), (13.5, 1.0, 1, 1));
}

#[test]
fn unknown_columns_and_filters_are_skipped_not_fatal() {
    use le_core::index::{Column, ColumnFilter};
    // Settings from a newer build: a column, a sort and a filter this
    // build does not know, and odd list options.
    let s = read(
        br#"{"projectsRoot":"C:/P","columns":[["Name",true],["Horsepower",true],["Make",false]],"sort":"Horsepower",
                "listFilters":[{"column":"Make","values":["Audi"]},{"column":"Horsepower","contains":"1"}],
                "listOptions":{"decimalSizes":true,"sparkles":1},"descending":true}"#,
    );
    assert_eq!(s.projects_root.as_deref(), Some(std::path::Path::new("C:/P")));
    assert_eq!(s.columns, [(Column::Name, true), (Column::Make, false)]);
    assert_eq!(s.sort, None);
    assert!(s.descending);
    assert_eq!(s.list_filters.len(), 1);
    assert_eq!(s.list_filters[0].column, Column::Make);
    assert!(s.list_options.decimal_sizes);
    // A whole bad block costs only that block.
    let s = read(br#"{"listOptions":7,"listFilters":{},"descending":true}"#);
    assert!(s.descending && s.list_filters.is_empty() && !s.list_options.decimal_sizes);
    // Filters and options survive a save and load.
    let mut f = ColumnFilter::new(Column::EngineCode);
    f.values.insert("CUNA".into());
    f.contains = "cu".into();
    let s = Settings {
        list_filters: vec![f],
        list_options: crate::browser::ListOptions { decimal_sizes: true, coloured_headers: true, empty_dash: true },
        columns: vec![(Column::Transmission, true)],
        ..Default::default()
    };
    assert_eq!(read(&serde_json::to_vec(&s).unwrap()), s);
}

#[test]
fn the_recent_list_keeps_ten_newest_first_and_drops_missing_folders() {
    let dir = std::env::temp_dir().join(format!("lt-recent-{}", std::process::id()));
    let mut s = Settings::default();
    for i in 0..12 {
        let p = dir.join(format!("p{i}.ltproj"));
        std::fs::create_dir_all(&p).unwrap();
        s.opened(&p);
    }
    assert_eq!(s.recent.len(), RECENT);
    assert_eq!(s.recent[0], dir.join("p11.ltproj"));
    s.opened(&dir.join("p5.ltproj"));
    assert_eq!(s.recent[0], dir.join("p5.ltproj"));
    assert_eq!(s.recent.iter().filter(|p| p.ends_with("p5.ltproj")).count(), 1);
    s.last_cursor = 77;
    assert_eq!(s.session(), Some((dir.join("p5.ltproj"), 77)));
    std::fs::remove_dir_all(dir.join("p5.ltproj")).unwrap();
    assert!(s.prune_recent());
    assert_eq!(s.recent.len(), RECENT - 1);
    assert_eq!(s.session(), None);
    let _ = std::fs::remove_dir_all(&dir);
}

fn temp_file(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("le-settings-{name}-{}-{}", std::process::id(), le_core::maps::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("settings.json")
}

#[test]
fn a_saved_file_carries_its_version() {
    let file = temp_file("saved");
    let s = Settings { descending: true, ..Default::default() };
    s.save_to(&file).unwrap();
    let text: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(text["schemaVersion"], super::SETTINGS_VERSION);
    assert_eq!(Settings::from_bytes(&std::fs::read(&file).unwrap()), s);
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn a_file_of_an_older_version_is_not_read_and_is_copied_aside_before_it_is_overwritten() {
    let file = temp_file("older");
    for old in [&br#"{"descending":true}"#[..], br#"{"schemaVersion":0,"descending":true}"#] {
        std::fs::write(&file, old).unwrap();
        let s = Settings::from_bytes(&std::fs::read(&file).unwrap());
        assert!(s.unreadable_now && !s.descending, "the defaults, and the start screen says so");
        s.save_to(&file).unwrap();
        assert_eq!(std::fs::read(le_core::userfile::unreadable_path(&file, old)).unwrap(), old);
        assert!(!Settings::from_bytes(&std::fs::read(&file).unwrap()).unreadable_now);
    }
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn a_newer_file_is_read_leniently_and_copied_aside_once_before_it_is_overwritten() {
    let file = temp_file("newer");
    let newer = br#"{"schemaVersion": 7, "descending": true, "somethingNew": [1, 2]}"#;
    std::fs::write(&file, newer).unwrap();
    let s = Settings::from_bytes(&std::fs::read(&file).unwrap());
    assert!(s.descending, "what this build understands is used");
    assert_eq!(std::fs::read(&file).unwrap(), newer, "reading changes nothing");
    s.save_to(&file).unwrap();
    let copy = file.with_file_name("settings.json.newer-7.bak");
    assert_eq!(std::fs::read(&copy).unwrap(), newer);
    let now: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(now["schemaVersion"], super::SETTINGS_VERSION);
    // Not again.
    s.save_to(&file).unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), newer);
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn low_performance_mode_is_automatic_unless_set_and_is_kept() {
    use super::LowPerformance::{Auto, Off, On};
    assert_eq!(Settings::default().low_performance, Auto);
    assert!(Auto.is_on(true) && !Auto.is_on(false), "automatic follows software drawing");
    assert!(On.is_on(false) && !Off.is_on(true), "the user's choice wins");
    let s = Settings { low_performance: On, ..Default::default() };
    let text = serde_json::to_string(&s).unwrap();
    assert!(text.contains("\"lowPerformance\":\"on\""), "{text}");
    assert_eq!(serde_json::from_str::<Settings>(&text).unwrap().low_performance, On);
    // A value from a newer build reads as automatic rather than losing the settings.
    let newer = text.replace("\"lowPerformance\":\"on\"", "\"lowPerformance\":\"lowest\"");
    assert_eq!(serde_json::from_str::<Settings>(&newer).unwrap().low_performance, Auto);
}

#[test]
fn the_window_place_is_kept_and_a_bad_one_opens_at_the_usual_size() {
    use super::WindowPlace;
    let place = WindowPlace { pos: Some([100.0, 50.0]), size: [1000.0, 700.0], maximized: true, scale: 1.5 };
    let s = Settings { window: Some(place), ..Default::default() };
    let text = serde_json::to_string(&s).unwrap();
    assert_eq!(serde_json::from_str::<Settings>(&text).unwrap().window, Some(place));
    assert_eq!(place.open_size(), [1000.0, 700.0]);
    assert_eq!(place.title_bar_px(), Some([900, 97]), "the middle of the title bar, in screen pixels");
    let bad = WindowPlace { pos: Some([f32::NAN, 0.0]), size: [3.0, -1.0], ..place };
    assert_eq!(bad.open_size(), WindowPlace::SIZE);
    assert_eq!(bad.title_bar_px(), None);
    assert_eq!(WindowPlace::default().title_bar_px(), None, "no position: the system places the window");
    // Junk in the file loses the place, not the settings.
    let junk = text.replace("\"maximized\":true", "\"maximized\":\"yes\"");
    assert_eq!(serde_json::from_str::<Settings>(&junk).unwrap().window, None);
}

#[test]
fn a_save_that_fails_is_told_once_and_a_save_that_works_clears_it() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("config");
    let mut saves = super::Saves::default();
    let mut settings = Settings::default();
    saves.save(&settings, &good);
    assert_eq!((saves.error.clone(), saves.note()), (None, None));
    let file = good.join("settings.json");
    let before = std::fs::read(&file).unwrap();

    // A folder cannot be made under a regular file.
    let blocked = file.join("under-a-file");
    let unchanged = settings.clone();
    settings.descending = true;
    saves.save(&settings, &blocked);
    let note = saves.note().expect("the failed save is remembered");
    assert!(note.starts_with(super::UNSAVED_NOTE), "{note}");
    assert!(saves.error.is_some());
    assert_eq!(std::fs::read(&file).unwrap(), before, "the file on disk is left alone");
    // Once per run of failures.
    saves.save(&settings, &blocked);
    assert_eq!(saves.note(), None);
    // Nothing about the settings themselves changed, in memory or in the file.
    assert_eq!(settings, Settings { descending: true, ..unchanged });
    assert!(!String::from_utf8(serde_json::to_vec(&settings).unwrap()).unwrap().contains("could not"));

    saves.save(&settings, &good);
    assert_eq!((saves.error.clone(), saves.note()), (None, None));
    assert_eq!(read(&std::fs::read(&file).unwrap()), settings);
    // A new run of failures is told again.
    saves.save(&settings, &blocked);
    assert!(saves.note().is_some());
}
