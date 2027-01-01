//! The Network group on the General page of Preferences: the proxy choice,
//! its address and the Test button.

use eframe::egui::{self, RichText};
use le_ui::dialog;

use super::{Mode, ProxySetting};
use crate::app::background::Background;

#[derive(Default)]
pub(crate) struct Network {
    /// What stands in the address field, also while it is not an address that can be kept.
    text: Option<String>,
    /// Why what stands in the field is not kept.
    refused: Option<String>,
    /// The test that is running.
    test: Option<Background<String>>,
    /// What the last test found.
    result: Option<String>,
}

impl Network {
    /// Draw the group. `url` is what Test asks for. True when the setting changed.
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, s: &mut ProxySetting, url: &str) -> bool {
        let before = s.clone();
        dialog::heading(ui, "Network");
        ui.weak("The proxy for the update check and for the reports you choose to send.");
        ui.radio_value(&mut s.mode, Mode::System, "Use the system setting").on_hover_text(
            "The HTTPS_PROXY and NO_PROXY variables, then on Windows the proxy server and its exceptions in the Windows proxy settings",
        );
        ui.radio_value(&mut s.mode, Mode::None, "No proxy");
        ui.horizontal(|ui| {
            let choice = ui.radio_value(&mut s.mode, Mode::Manual, "This proxy:");
            let text = self.text.get_or_insert_with(|| s.address.clone());
            let field = ui
                .add(egui::TextEdit::singleline(text).hint_text("http://host:port").desired_width(240.0))
                .labelled_by(choice.id)
                .on_hover_text(super::KINDS);
            if field.changed() {
                // Only an address that can be used is kept, so a password typed here never reaches the settings file.
                match super::parse(text) {
                    Ok(address) => {
                        s.address = address.to_string();
                        self.refused = None;
                    }
                    Err(why) => {
                        s.address.clear();
                        self.refused = Some(why);
                    }
                }
                s.mode = Mode::Manual;
            }
        });
        if s.mode == Mode::Manual
            && let Some(why) = &self.refused
        {
            ui.label(RichText::new(why).small().color(ui.visuals().error_fg_color));
        }
        let changed = *s != before;
        if changed {
            super::set(s);
            self.result = None;
        }
        if let Some(answer) = self.test.as_ref().and_then(Background::poll) {
            self.test = None;
            self.result = Some(answer.unwrap_or_else(|failed| failed.message("The test stopped without an answer.")));
        }
        ui.horizontal(|ui| {
            let idle = self.test.is_none();
            if dialog::secondary(ui, "Test", idle)
                .on_hover_text("Ask llandoweditor.tuning.wales for its list of releases, as the update check does, and say what happened")
                .clicked()
            {
                let (setting, url) = (s.clone(), url.to_owned());
                self.result = None;
                self.test = Some(Background::spawn(ui.ctx(), "proxy test", move || super::test(&setting, &url)));
            }
            if !idle {
                ui.spinner();
                ui.weak("Testing…");
            }
        });
        if let Some(result) = &self.result {
            ui.add(egui::Label::new(RichText::new(result).small()).wrap());
        }
        ui.weak(super::KINDS);
        changed
    }
}
