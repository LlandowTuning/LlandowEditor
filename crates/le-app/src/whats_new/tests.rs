use super::*;
use crate::app::settings::Settings;
use egui_kittest::{Harness, kittest::Queryable};

const LIST: &str = "# Changelog\n\nPreamble.\n\n## [Unreleased]\n\n- Not yet out.\n\n## [0.0.9] - 2026-01-01\n\n- Nine.\n\n\
## [0.0.12] - 2026-03-01\r\n\r\n### Editor\r\n\r\n- A **bold** `word` that\r\n  carries on.\r\n\r\nPlain words.\r\n\r\n\
## [0.0.x] - damaged\n\n- From a damaged heading.\n\n## Notes\n\n- From an unknown heading.\n\n## 0.0.10\n\n- Ten.\n\n\
[0.0.10]: https://example.invalid/10\n";

fn names(releases: &[&Release]) -> Vec<u64> {
    releases.iter().map(|r| r.version[2]).collect()
}

#[test]
fn versions_compare_as_numbers() {
    assert!(version("0.0.10") > version("0.0.9"));
    assert!(version("0.1.0") > version("0.0.99"));
    for bad in ["", "1", "1.2", "1.2.3.4", "1.2.x", "v1.2.3"] {
        assert_eq!(version(bad), None, "{bad:?}");
    }
}

#[test]
fn the_parser_keeps_released_versions_newest_first() {
    let releases = parse(LIST);
    assert_eq!(releases.iter().map(|r| r.version).collect::<Vec<_>>(), [[0, 0, 12], [0, 0, 10], [0, 0, 9]]);
    assert_eq!(releases[0].title, "0.0.12 - 2026-03-01");
    assert_eq!(
        releases[0].lines,
        [Line::Heading("Editor".into()), Line::Bullet("A bold word that carries on.".into()), Line::Text("Plain words.".into())]
    );
    // Neither the reference link nor the damaged and unknown sections came along.
    assert_eq!(releases[1].lines, [Line::Bullet("Ten.".into())]);
}

#[test]
fn an_empty_or_unreleased_only_file_has_no_versions() {
    assert!(parse("").is_empty());
    assert!(parse("# Changelog\n\n## [Unreleased]\n\n- Soon.\n").is_empty());
    let none = shown(&[], Some([0, 0, 9]), [0, 0, 12]);
    assert_eq!(none.note.as_deref(), Some("This build has no notes for a released version."));
    assert!(none.releases.is_empty());
}

#[test]
fn an_update_shows_each_version_since_the_last_one_seen() {
    let releases = parse(LIST);
    let new = shown(&releases, Some([0, 0, 9]), [0, 0, 12]);
    assert_eq!((names(&new.releases), new.note), (vec![12, 10], None));
    // Versions newer than this build are not part of the update.
    assert_eq!(names(&shown(&releases, Some([0, 0, 9]), [0, 0, 10]).releases), [10]);
    // From the Help menu: everything.
    assert_eq!(names(&shown(&releases, None, [0, 0, 12]).releases), [12, 10, 9]);
}

#[test]
fn a_build_missing_from_the_list_is_said_and_the_newest_entry_given() {
    let releases = parse(LIST);
    let missing = shown(&releases, Some([0, 0, 12]), [0, 0, 13]);
    assert_eq!(missing.note.as_deref(), Some("There are no notes for version 0.0.13. These are the newest there are."));
    assert_eq!(names(&missing.releases), [12]);
}

#[test]
fn the_window_lists_the_notes_and_closes_with_escape() {
    let mut window = WhatsNew::default();
    window.open();
    window.releases = parse(LIST);
    let mut h = Harness::builder()
        .with_size([800.0, 600.0])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, window: &mut WhatsNew| window.show(ui.ctx()), window);
    h.run_steps(3);
    h.get_by_label("Version 0.0.12 - 2026-03-01");
    h.get_by_label("Nine.");
    assert!(h.query_by_label("Not yet out.").is_none());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(!h.state().open);
    assert!(h.query_by_label("Nine.").is_none());
}

#[test]
fn help_opens_the_window_from_the_built_in_change_list() {
    let mut app = crate::tests::app(&egui::Context::default());
    app.run(&egui::Context::default(), crate::chrome::Cmd::WhatsNew);
    assert!(app.shell.whats_new.open && app.shell.whats_new.after.is_none());
    assert_eq!(app.shell.whats_new.releases, parse(CHANGELOG));
}

/// Start `build` with `settings` stored in `file`, as the editor does.
fn start(file: &std::path::Path, build: &str) -> (Option<Notice>, Settings) {
    let used_before = file.exists();
    let mut settings = std::fs::read(file).map(|b| Settings::from_bytes(&b)).unwrap_or_default();
    let notice = at_start(&mut settings, used_before, build, |s| store(s, Some(file)));
    (notice, settings)
}

#[test]
fn a_first_install_announces_nothing_and_the_next_update_does_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("new-folder").join("settings.json");
    let (notice, settings) = start(&file, "0.0.9");
    assert_eq!((notice, settings.last_seen_version.as_deref()), (None, Some("0.0.9")));
    assert_eq!(start(&file, "0.0.9").0, None);
    assert_eq!(start(&file, "0.0.10").0, Some(Notice { since: Some([0, 0, 9]) }));
    assert_eq!(start(&file, "0.0.10").0, None, "it does not come back");
    // Going back and forth does not announce a version twice.
    let (notice, settings) = start(&file, "0.0.9");
    assert_eq!((notice, settings.last_seen_version.as_deref()), (None, Some("0.0.10")));
    assert_eq!(start(&file, "0.0.10").0, None);
}

#[test]
fn settings_from_an_earlier_build_are_announced_and_keep_their_choices() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    std::fs::write(&file, br#"{"schemaVersion":1,"restoreLast":true}"#).unwrap();
    let (notice, settings) = start(&file, "0.0.13");
    assert_eq!(notice, Some(Notice { since: None }));
    assert!(settings.restore_last);
    assert!(Settings::from_bytes(&std::fs::read(&file).unwrap()).restore_last);
}

#[test]
fn a_settings_file_that_cannot_be_read_or_written_does_not_bring_the_notice_back() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    std::fs::write(&file, b"not settings").unwrap();
    assert_eq!(start(&file, "0.0.12").0, None);
    assert_eq!(start(&file, "0.0.12").0, None);
    // A value that is not a version is as none; the rest of the file is kept.
    std::fs::write(&file, br#"{"schemaVersion":1,"restoreLast":true,"lastSeenVersion":7}"#).unwrap();
    let (notice, settings) = start(&file, "0.0.12");
    assert!(notice.is_some() && settings.restore_last);
    assert_eq!(start(&file, "0.0.12").0, None);
    // A folder where the file should be: nothing can be stored or announced.
    let blocked = dir.path().join("blocked.json");
    std::fs::create_dir(&blocked).unwrap();
    let mut settings = Settings { last_seen_version: Some("0.0.11".into()), ..Settings::default() };
    assert_eq!(at_start(&mut settings, true, "0.0.12", |s| store(s, Some(&blocked))), None);
    assert_eq!(at_start(&mut Settings::default(), true, "0.0.12", |s| store(s, None)), None);
}

#[test]
fn only_this_build_is_news_when_no_version_was_recorded() {
    let releases = parse(LIST);
    for build in [[0, 0, 12], [0, 0, 10]] {
        assert_eq!(names(&shown(&releases, Some(just_before(build)), build).releases), [build[2]]);
    }
    assert_eq!(just_before([0, 1, 0]), [0, 0, u64::MAX]);
    assert_eq!(just_before([1, 0, 0]), [0, u64::MAX, u64::MAX]);
}

#[test]
fn the_notice_takes_no_focus_and_its_button_opens_the_window() {
    let window = WhatsNew { notice: Some(Notice { since: Some([0, 0, 1]) }), ..WhatsNew::default() };
    let mut h = Harness::builder()
        .with_size([800.0, 600.0])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, window: &mut WhatsNew| window.show(ui.ctx()), window);
    h.run_steps(3);
    h.get_by_label(&format!("Updated to {}", crate::BUILD));
    assert!(h.ctx.memory(|m| m.focused()).is_none() && !h.state().open);
    h.get_by_label("What's new").click();
    h.run_steps(3);
    assert!(h.state().open && h.state().notice.is_none());
    assert_eq!(h.state().after, Some([0, 0, 1]));
    assert!(h.query_by_label(&format!("Updated to {}", crate::BUILD)).is_none());
}

#[test]
fn the_notice_can_be_dismissed() {
    let window = WhatsNew { notice: Some(Notice { since: None }), ..WhatsNew::default() };
    let mut h = Harness::builder()
        .with_size([800.0, 600.0])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, window: &mut WhatsNew| window.show(ui.ctx()), window);
    h.run_steps(3);
    h.get_by_label("Dismiss notice").click();
    h.run_steps(3);
    assert!(h.state().notice.is_none() && !h.state().open);
}
