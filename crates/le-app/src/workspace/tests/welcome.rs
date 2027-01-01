use super::*;
use crate::app::settings::Settings;
use crate::app::startup::session_start;
use theme::ThemeKind::{self, Dark, HighContrast, Light};

fn start(width: f32, height: f32, kind: ThemeKind, font: f32) -> Harness<'static, EditorWindow> {
    let mut h = harness(Page::Projects, width, kind);
    h.set_size(vec2(width, height));
    let ctx = h.ctx.clone();
    theme::apply_look(&ctx, kind, font);
    let app = h.state_mut();
    app.workspace.editors.clear();
    app.workspace.open_welcome(&ctx);
    h.run();
    h
}

#[test]
fn welcome_preference_is_saved_and_reversible_from_help() {
    let mut h = start(1150., 720., Light, theme::BODY_SIZE);
    h.get_by_role_and_label(egui::Role::Image, "Llandow Editor");
    h.get_by_label("Welcome");
    h.get_by_label("Our mission");
    assert!(h.query_by_label("New project…").is_none());
    let old = Settings::from_bytes(br#"{"schemaVersion":1,"restoreLast":true}"#);
    assert!(session_start(&old, None, true).1);
    assert!(!session_start(&old, None, false).1);
    h.get_by_role_and_label(egui::Role::CheckBox, "Don’t show again").click();
    h.run();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    h.state().settings.save_to(&path).unwrap();
    let saved = Settings::from_bytes(&std::fs::read(path).unwrap());
    assert!(!session_start(&saved, None, true).1);
    h.get_by_label("Continue").click();
    h.run();
    h.get_by_label("New project…");
    assert!(h.query_by_label("Welcome").is_none());
    h.get_by_role_and_label(egui::Role::Tab, "Help").click();
    h.run();
    h.get_by_label("Welcome screen").click();
    h.run();
    h.get_by_label("Don’t show again").click();
    h.run();
    assert!(session_start(&h.state().settings, None, true).1);
    h.key_press(egui::Key::Escape);
    h.run();
    h.get_by_label("Welcome screen");
    assert_eq!(h.state().workspace.page, Page::Help);
}

#[test]
fn welcome_links_to_the_editor_and_allows_keyboard_dismissal() {
    let mut h = start(900., 620., Dark, theme::BODY_SIZE);
    h.get_by_role_and_label(egui::Role::Link, "llandoweditor.tuning.wales").click();
    h.step();
    assert!(
        h.output()
            .platform_output
            .commands
            .iter()
            .any(|c| { matches!(c, egui::OutputCommand::OpenUrl(url) if url.url == "https://llandoweditor.tuning.wales") })
    );
    h.get_by_label("Continue");
    h.key_press(egui::Key::Enter);
    h.run();
    h.get_by_label("New project…");
    assert!(!h.state().settings.hide_welcome);
}

#[test]
fn welcome_actions_fit_at_minimum_window_size_and_large_type() {
    for (w, h, font) in [(640., 360., theme::BODY_SIZE), (640., 360., 24.), (450., 680., 24.), (550., 340., theme::BODY_SIZE)] {
        let mut app = start(w, h, HighContrast, font);
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(w, h));
        let link = app.get_by_label("llandoweditor.tuning.wales").rect();
        let check = app.get_by_label("Don’t show again").rect();
        let proceed = app.get_by_label("Continue").rect();
        let sample = app.get_by_label("Open a sample project").rect();
        assert!(viewport.contains_rect(sample) && sample.bottom() < check.top(), "{sample:?} {check:?}");
        assert!(viewport.contains_rect(link) && link.bottom() < check.top(), "{link:?} {check:?}");
        assert!(viewport.contains_rect(check) && viewport.contains_rect(proceed) && !check.intersects(proceed), "{check:?} {proceed:?}");
        app.get_by_label("Continue").click();
        app.run();
        assert!(app.state().workspace.welcome.is_none());
    }
}

#[cfg(feature = "render-tests")]
#[test]
fn render_welcome() {
    let Some(dir) = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from) else { return };
    for (name, width, height, kind, font) in [
        ("light", 1280., 800., Light, theme::BODY_SIZE),
        ("dark", 1050., 660., Dark, theme::BODY_SIZE),
        ("compact", 640., 360., Light, theme::BODY_SIZE),
        ("contrast", 640., 360., HighContrast, 24.),
        ("narrow", 460., 680., Dark, theme::BODY_SIZE),
        ("hidpi", 1100., 680., Light, theme::BODY_SIZE),
    ] {
        let mut h = start(width, height, kind, font);
        if name == "hidpi" {
            h.set_pixels_per_point(2.);
            h.run();
            h.set_size(vec2(width, height));
            h.run();
            h.get_by_label("Don’t show again").click();
            h.run();
            assert!(h.state().settings.hide_welcome);
        }
        h.run();
        h.render().unwrap().save(dir.join(format!("welcome-{name}.png"))).unwrap();
    }
}

#[test]
fn the_sample_link_makes_the_sample_and_asks_for_its_window() {
    let dir = tempfile::tempdir().unwrap();
    // The Help page, so that no project list indexes the folder.
    let mut h = harness(Page::Help, 1150., Light);
    h.state_mut().settings.projects_root = Some(dir.path().to_path_buf());
    let ctx = h.ctx.clone();
    h.state_mut().workspace.open_welcome(&ctx);
    h.run_steps(3);
    h.get_by_label("Open a sample project").click();
    h.run_steps(3);
    let sample = dir.path().join("Sample project.ltproj");
    assert!(sample.is_dir() && h.state().workspace.welcome.is_none());
    assert_eq!(h.state().asks, [Ask::NewWindow(Some(sample.clone()))]);
    h.state_mut().asks.clear();
    h.get_by_label("Sample project").click();
    h.run_steps(3);
    assert_eq!(h.state().asks, [Ask::NewWindow(Some(sample))]);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
