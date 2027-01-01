//! Render the management window with both native and WASM plugins installed.
//! The native account is a static example, with no access to any real account.
use super::*;
use crate::services::extensions::{
    Blocked, FILE_NAME, Guarded,
    tests::{TempDir, start_with},
};
use crate::theme::{self, ThemeKind};
use le_services::ui::{Extension, ExtensionFactory, ExtensionInfo, ExtensionUse, HostContext, UseKind};
use le_services::{ProviderState, Services};

const NAME: &str = "extension Example";

#[derive(Clone, Copy)]
enum Account {
    SignIn,
    NoticeError,
}

impl ExtensionFactory for Account {
    fn info(&self) -> ExtensionInfo {
        ExtensionInfo {
            id: "test-account",
            name: NAME,
            version: "0.0.1",
            publisher: "Example Services",
            description: "Identify ECU files automatically, look up VINs, scan for maps, check and correct export checksums, convert definitions, translate text and send feedback through example.org.",
            uses: &[
                ExtensionUse { kind: UseKind::Network, detail: "Identify new ECU files automatically." },
                ExtensionUse { kind: UseKind::SignIn, detail: "Sign in through your browser." },
            ],
        }
    }

    fn connection_manifest(&self) -> Option<&'static str> {
        Some(
            r#"id = "test-account"
connection = "test-account"
name = "extension Example"
author = "Example Services"
version = "0.0.1"
interface = 1
revision = 6
wasm = "connection.wasm"
"#,
        )
    }

    fn start(&self, _host: &HostContext<'_>) -> Result<Box<dyn Extension>, String> {
        Ok(Box::new(*self))
    }
}

impl Extension for Account {
    fn name(&self) -> &str {
        NAME
    }
    fn begin_frame(&mut self) {}
    fn covers(&self) -> bool {
        false
    }
    fn show_cover(&mut self, _ui: &mut egui::Ui) {}
    fn online(&self) -> bool {
        false
    }
    fn services(&self) -> Services {
        Arc::new(le_services::testing::FakeServices::default())
    }
    fn status_bar(&mut self, _ui: &mut egui::Ui) {}
    fn about_line(&self) -> Option<String> {
        None
    }
    fn state(&self) -> ProviderState {
        ProviderState::NeedsSignIn { message: "Sign in for automatic ECU identification or continue editing offline.".into() }
    }

    fn show_account(&mut self, ui: &mut egui::Ui) -> bool {
        let p = theme::pal();
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(10., 8.);
            ui.spacing_mut().button_padding = egui::vec2(12., 5.);
            let button = |ui: &mut egui::Ui, text: &str| {
                ui.add(egui::Button::new(RichText::new(text).color(p.on_accent)).fill(p.accent)
                    .stroke(egui::Stroke::NONE).min_size(egui::vec2(0., 30.)));
            };
            match self {
                Self::SignIn => {
                    ui.label(RichText::new("Sign in to example.org").size(16.).strong());
                    ui.label("Sign in through your browser to identify new and pending ECU files automatically.");
                    ui.horizontal_wrapped(|ui| {
                        button(ui, "Sign in");
                        let _ = ui.link("Use a different account");
                    });
                }
                Self::NoticeError => {
                    ui.label(RichText::new("Register this machine").size(16.).strong());
                    ui.label("Register this computer to enable automatic ECU identification.");
                    egui::Frame::new().corner_radius(5.).inner_margin(10.).fill(p.warning().gamma_multiply(0.08))
                        .stroke((1., p.warning().gamma_multiply(0.35))).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 4.;
                            ui.colored_label(p.warning(), "Registration notice unavailable");
                            ui.label("example.org could not provide the notice. Try again later or contact Example Services and quote “not_found”.");
                        });
                    button(ui, "Retry");
                }
            }
            ui.weak("You can keep editing offline.");
        });
        true
    }
}

#[test]
fn the_account_action_is_visible_on_open_at_desktop_and_compact_sizes() {
    for (name, size, theme, stage, label) in [
        ("signin", [1280., 800.], ThemeKind::Light, Account::SignIn, "Sign in"),
        ("notice-error", [1280., 800.], ThemeKind::Dark, Account::NoticeError, "Retry"),
        ("compact", [416., 684.], ThemeKind::Light, Account::NoticeError, "Retry"),
        ("contrast", [416., 684.], ThemeKind::HighContrast, Account::SignIn, "Sign in"),
    ] {
        let dir = TempDir::new(name);
        let plugins = dir.0.join("plugins");
        le_ext::examples::install(&plugins, &["ff-runs", "map-percent"]).unwrap();
        Blocked::accepting(&[stage.info()]).save(&dir.0.join(FILE_NAME)).unwrap();
        let mut window = PluginsWindow::with_paths(plugins, Some(dir.0.join("plugins.json")), None, Limits::default());
        let immediate = window.register_connections(vec![Box::new(stage)], false);
        window.extensions = start_with(immediate, Some(&dir.0), false, false, &[]).1;
        window.rescan();
        window.finish_checks();
        window.pump(&egui::Context::default());
        let account = window.extensions.take_started();
        window.open_account();
        let mut h = Harness::builder()
            .with_size(size)
            .with_pixels_per_point(1.5)
            .with_max_steps(40)
            .with_context_setup(move |ctx| {
                theme::apply(ctx);
                theme::apply_look(ctx, theme, theme::BODY_SIZE);
            })
            .build_ui_state(
                |ui, (window, account): &mut (PluginsWindow, Guarded)| {
                    ui.painter().rect_filled(ui.ctx().content_rect(), 0., theme::pal().face);
                    window.pump(ui.ctx());
                    window.show_management(ui.ctx(), Some(account));
                },
                (window, account.unwrap()),
            );
        h.run();
        let screen = h.ctx.content_rect();
        let button = h.get_by_label(label).rect();
        let heading = h.get_by_label("extension Example 0.0.1").rect();
        assert!(screen.contains_rect(heading) && screen.contains_rect(button), "{name} {heading:?} {button:?} in {screen:?}");
        assert!(heading.bottom() < button.top());
        assert_eq!(h.state().0.installed(Some(&h.state().1)).len(), 3);
        if let Some(out) = std::env::var_os("LT_RENDER_DIR") {
            let path = PathBuf::from(out).join(format!("plugins-{name}.png"));
            h.render().expect("a graphics adapter").save(path).unwrap();
        }
        if size[0] > 1000. {
            h.get_by_label("Map percentage").click();
            h.run();
            assert!(h.query_by_label(label).is_none(), "the account belongs to the native plugin only");
            if let Some(out) = std::env::var_os("LT_RENDER_DIR") {
                let path = PathBuf::from(out).join(format!("plugins-module-{name}.png"));
                h.render().expect("a graphics adapter").save(path).unwrap();
            }
            h.get_by_label(NAME).click();
            h.run();
            h.get_by_label(label);
        } else {
            assert!(h.query_by_label("Map percentage").is_none(), "the narrow view uses a picker");
            h.get_by_label("Selected plugin").click();
            h.run();
            h.get_by_label("Map percentage").click();
            h.run();
            assert!(h.query_by_label(label).is_none(), "the picker changes the selected plugin");
        }
    }
}
