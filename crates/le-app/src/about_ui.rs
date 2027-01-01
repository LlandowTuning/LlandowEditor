//! Help > About: one window with two pages, About (what this build is) and
//! Licence (the terms LlandowEditor is used under, where its source is, the
//! full licence text and the notices of the open-source parts it is built
//! from). Everything shown here is in the program, so it reads offline.

use eframe::egui;
use le_ui::dialog;

use crate::kit::{self, TabItem};

/// The page the About window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    About,
    Licence,
}

impl Page {
    fn label(self) -> &'static str {
        match self {
            Page::About => "About",
            Page::Licence => "Licence",
        }
    }
}

const WEBSITE: &str = "https://tuning.wales";
pub(crate) const RELEASE_URL: &str = "https://llandoweditor.tuning.wales";
const AGPL_URL: &str = "https://www.gnu.org/licenses/agpl-3.0.html";

/// Where the complete source code of this program is offered to its users (AGPL
/// section 13). The one place this address is written.
pub const SOURCE_URL: &str = "https://llandoweditor.tuning.wales/updates/";

/// The licence text, as in the repository's `LICENSE`.
const LICENCE_TEXT: &str = include_str!("../../../LICENSE");
const PLUGIN_EXCEPTION: &str = include_str!("../../../PLUGIN-EXCEPTION.md");

/// The generated list of every package the program is built from and its
/// licence (`python tools/third_party_licences.py`).
const THIRD_PARTY: &str = include_str!("../../../THIRD-PARTY-NOTICES.md");

/// The icon font's own licence, shipped with it (MIT: the notice must go with the app).
const ICONS_LICENCE: &str = include_str!("../../../packaging/fonts/lt-icons-LICENSE.txt");

/// The open-source parts LlandowEditor is built on, with the licences they are used under.
const COMPONENTS: [(&str, &str); 10] = [
    ("Rust standard library", "MIT or Apache-2.0"),
    ("egui, eframe, egui_extras (user interface)", "MIT or Apache-2.0"),
    ("wgpu (drawing)", "MIT or Apache-2.0"),
    ("glow, glutin (drawing with OpenGL)", "MIT, Apache-2.0 or Zlib; Apache-2.0"),
    ("rfd (file dialogs)", "MIT"),
    ("serde, serde_json (settings and project files)", "MIT or Apache-2.0"),
    ("wasmtime (plugins)", "Apache-2.0 with LLVM exception"),
    ("ureq, rustls (the network, for plugins that declare it)", "MIT or Apache-2.0; the notices list the rest"),
    ("egui's default fonts (Ubuntu-Light, Hack, Noto Emoji, emoji-icon-font)", "Ubuntu Font Licence 1.0, OFL-1.1, MIT or Apache-2.0"),
    ("lt-icons (icon font, after work by John Slegers)", "MIT"),
];

#[derive(Default)]
pub struct AboutUi {
    pub open: bool,
    pub page: Page,
    /// This installation's serial number, and a note when it had to be made again.
    /// It is kept on this computer; it is not derived from the machine and not sent anywhere by the editor.
    pub serial: Option<(String, Option<String>)>,
    /// What the window is drawn with (`None` in the tests, which draw nothing).
    pub drawing: Option<crate::app::graphics::Drawing>,
    /// Low performance mode is on (set each frame by the window).
    pub low_performance: bool,
}

impl AboutUi {
    pub fn open_at(&mut self, page: Page) {
        self.open = true;
        self.page = page;
    }

    /// `standing`: the account extension's line about this machine, such as
    /// whether the launch check has opened the editor (`None` when there is no
    /// extension: nothing is shown).
    pub fn show(&mut self, ctx: &egui::Context, standing: Option<&str>) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        dialog::window(ctx, "About LlandowEditor").open(&mut open).resizable(false).collapsible(false).default_width(560.0).show(
            ctx,
            |ui| {
                let pages = [Page::About, Page::Licence].map(|page| TabItem::new(page, page.label()));
                if let Some(page) = kit::tabs(ui, self.page, &pages) {
                    self.page = page;
                }
                ui.add_space(5.);
                match self.page {
                    Page::About => {
                        let height = (ctx.content_rect().height() - 155.).max(120.);
                        egui::ScrollArea::both().id_salt("about-details").min_scrolled_height(height).max_height(height).show(ui, |ui| {
                            about(ui, standing, self.serial.as_ref(), self.drawing.as_ref(), self.low_performance);
                        });
                    }
                    Page::Licence => licence(ui),
                }
            },
        );
        self.open = open;
    }
}

fn about(
    ui: &mut egui::Ui,
    standing: Option<&str>,
    serial: Option<&(String, Option<String>)>,
    drawing: Option<&crate::app::graphics::Drawing>,
    low_performance: bool,
) {
    ui.horizontal_wrapped(|ui| {
        let p = crate::theme::pal();
        let (tile, _) = ui.allocate_exact_size(egui::Vec2::splat(42.), egui::Sense::hover());
        ui.painter().rect_filled(tile, 6., p.accent);
        kit::glyph(ui, tile.center(), crate::chrome::icon::APP, 22., p.on_accent);
        ui.vertical(|ui| {
            let size = egui::TextStyle::Heading.resolve(ui.style()).size + 4.;
            ui.label(egui::RichText::new("LlandowEditor").font(dialog::emphasis(ui.ctx(), size)));
            ui.weak(format!("Version {}", crate::services::feedback::BUILD));
        });
    });
    ui.label("Edit ECU files, compare versions and work with maps and plugins.");
    ui.add_space(8.0);
    egui::Grid::new("about-facts").num_columns(2).spacing([18.0, 6.0]).show(ui, |ui| {
        ui.weak("Publisher");
        ui.label("Llandow Tuning");
        ui.end_row();
        ui.weak("Website");
        ui.hyperlink_to(WEBSITE.trim_start_matches("https://"), WEBSITE);
        ui.end_row();
        ui.weak("Latest release");
        ui.hyperlink_to(RELEASE_URL.trim_start_matches("https://"), RELEASE_URL);
        ui.end_row();
        ui.weak("Source code");
        ui.hyperlink_to(SOURCE_URL.trim_start_matches("https://"), SOURCE_URL);
        ui.end_row();
        if let Some((serial, _)) = serial {
            ui.weak("Serial number");
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(serial).monospace());
                if ui.button("Copy").on_hover_text("Copy the serial number").clicked() {
                    ui.ctx().copy_text(serial.clone());
                }
            });
            ui.end_row();
        }
        if let Some(drawing) = drawing {
            ui.weak("Drawing");
            ui.label(drawing.line());
            ui.end_row();
        }
        if low_performance {
            ui.weak("Performance");
            ui.label("Low performance mode: about 30 frames a second, no animation");
            ui.end_row();
        }
        // Without an account extension (the default build) there is nothing to say.
        if let Some(standing) = standing {
            ui.weak("This machine");
            ui.label(standing);
            ui.end_row();
        }
    });
    if let Some((_, Some(note))) = serial {
        ui.add_space(4.0);
        ui.weak(note);
    }
    if drawing.is_some_and(|d| d.software) {
        ui.add_space(4.0);
        ui.colored_label(ui.visuals().warn_fg_color, crate::app::graphics::SOFTWARE_NOTE);
    }
    ui.add_space(8.0);
    // Required notice (NAME-AND-ATTRIBUTION.md, AGPL section 7(b)): every
    // version built from this code must keep it here, legible and unaltered.
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label("Based on LlandowEditor by Llandow Tuning —");
        ui.hyperlink_to(WEBSITE, WEBSITE);
    });
    ui.weak(
        "Copyright © Llandow Tuning. Free software under the GNU Affero General Public License version 3 only, \
         with no warranty; see Licence.",
    );
}

fn licence(ui: &mut egui::Ui) {
    // The window is as tall as the About page left it: ask for room to read in.
    let height = (ui.ctx().content_rect().height() - 160.).clamp(130., 475.);
    egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).show(ui, |ui| {
        ui.strong("LlandowEditor");
        ui.label(
            "You may use, share and change LlandowEditor under the GNU Affero General Public License, version 3 only \
             (AGPLv3), as published by the Free Software Foundation.",
        );
        ui.add_space(4.0);
        dialog::heading(ui, "Plugins can be closed source");
        ui.label(
            "You may write and sell plugins without publishing their source. Your plugin must use only the documented \
             WebAssembly plugin interface to communicate with the editor and contain no AGPL-covered editor code. \
             You may use the MIT-licensed plugin SDK.",
        );
        ui.add_space(4.0);
        dialog::heading(ui, "Distributing, modifying or repackaging the editor");
        ui.label(
            "If you distribute the original, modified or repackaged editor, you must make the complete source for \
             that version available to every recipient under AGPLv3. For public downloads, publish the full source \
             or a link to it alongside the download at no extra charge.",
        );
        ui.label(
            "If you build AGPL-covered editor code into another application and distribute it, the entire application \
             must be open source under AGPLv3. Include the source for all modules and libraries that form part of \
             that program, plus its build and installation scripts.",
        );
        ui.label(
            "If people use your modified version over a network, you must prominently offer each of them a free \
             download of its complete source.",
        );
        ui.add_space(4.0);
        ui.weak(
            "LlandowEditor comes with ABSOLUTELY NO WARRANTY. It edits ECU calibration data; it does not correct \
             checksums for you unless it says so, and the results of what you write to a vehicle are your \
             responsibility.",
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Source code of this version:");
            ui.hyperlink_to(SOURCE_URL, SOURCE_URL);
        });
        ui.horizontal(|ui| {
            ui.label("The licence on the web:");
            ui.hyperlink_to("GNU AGPL v3", AGPL_URL);
        });
        ui.add_space(4.0);
        ui.label("Optional extensions may have their own licences.");
        ui.add_space(4.0);
        ui.label(
            "Other versions may use the LlandowEditor name, but must credit LlandowEditor by Llandow Tuning and must \
             not claim to be the official release.",
        );
        ui.horizontal(|ui| {
            ui.label("Latest official release");
            ui.hyperlink_to(RELEASE_URL.trim_start_matches("https://"), RELEASE_URL);
        });
        ui.add_space(8.0);
        egui::CollapsingHeader::new("Full licence text (GNU Affero General Public License, version 3)").id_salt("licence-full-text").show(
            ui,
            |ui| {
                text_pane(ui, "licence-full-text-pane", LICENCE_TEXT);
            },
        );
        egui::CollapsingHeader::new("Plugin exception (AGPL section 7)").id_salt("licence-plugin-exception").show(ui, |ui| {
            text_pane(ui, "licence-plugin-exception-pane", PLUGIN_EXCEPTION);
        });
        egui::CollapsingHeader::new("Third-party notices (every package this program is built from)").id_salt("licence-third-party").show(
            ui,
            |ui| {
                text_pane(ui, "licence-third-party-pane", THIRD_PARTY);
            },
        );
        ui.add_space(12.0);
        dialog::heading(ui, "Open-source components");
        ui.label("LlandowEditor is built with these, under their own licences:");
        ui.add_space(4.0);
        egui::Grid::new("licence-components").num_columns(2).spacing([16.0, 3.0]).striped(true).show(ui, |ui| {
            for (what, licence) in COMPONENTS {
                ui.label(what);
                ui.weak(licence);
                ui.end_row();
            }
        });
        ui.add_space(12.0);
        ui.strong("lt-icons");
        ui.add(egui::Label::new(egui::RichText::new(ICONS_LICENCE.trim()).small()).wrap());
    });
}

/// A long text in a scrolling pane of its own, drawn a screenful of lines at a
/// time so a large text costs nothing while it is closed or scrolled away.
fn text_pane(ui: &mut egui::Ui, id: &str, text: &str) {
    let lines: Vec<&str> = text.lines().collect();
    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    egui::ScrollArea::both().id_salt(id).max_height(240.0).auto_shrink([false, true]).show_rows(ui, row, lines.len(), |ui, range| {
        for line in &lines[range] {
            ui.add(egui::Label::new(egui::RichText::new(*line).monospace().small()).wrap_mode(egui::TextWrapMode::Extend));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    fn harness(page: Page, standing: Option<&'static str>) -> egui_kittest::Harness<'static, AboutUi> {
        let mut about = AboutUi::default();
        about.open_at(page);
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(900.0, 900.0))
            .with_context_setup(crate::theme::apply)
            .build_ui_state(move |ui, about: &mut AboutUi| about.show(ui.ctx(), standing), about);
        h.step();
        h.step();
        h
    }

    #[test]
    fn the_about_page_names_the_licence_the_source_and_the_credit() {
        let h = harness(Page::About, None);
        h.get_by_label("LlandowEditor");
        h.get_by_label_contains("Free software under the GNU Affero General Public License version 3 only");
        h.get_by_label_contains("no warranty");
        h.get_by_label_contains("Based on LlandowEditor by Llandow Tuning");
        h.get_by_label("Latest release");
        h.get_by_label(RELEASE_URL.trim_start_matches("https://"));
        h.get_by_label(SOURCE_URL.trim_start_matches("https://"));
        assert!(h.query_by_label_contains("proprietary").is_none(), "nothing on the About page calls it proprietary");
        assert!(h.query_by_label_contains("This machine").is_none(), "no extension, no line about this machine");
    }

    #[test]
    fn software_drawing_is_named_with_what_to_do_about_it() {
        let mut about = AboutUi {
            drawing: Some(crate::app::graphics::Drawing::new("Microsoft Basic Render Driver", "Dx12", true)),
            ..Default::default()
        };
        about.open_at(Page::About);
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(900.0, 900.0))
            .with_context_setup(crate::theme::apply)
            .build_ui_state(|ui, about: &mut AboutUi| about.show(ui.ctx(), None), about);
        h.step();
        h.step();
        h.get_by_label("In software (Microsoft Basic Render Driver, Dx12)");
        h.get_by_label_contains("No working 3D graphics was found");
        assert!(h.query_by_label("Performance").is_none(), "only said while the mode is on");
    }

    #[test]
    fn low_performance_mode_is_named_while_it_is_on() {
        let mut about = AboutUi {
            drawing: Some(crate::app::graphics::Drawing::new("NVIDIA GeForce RTX 3060", "Dx12", false)),
            low_performance: true,
            ..Default::default()
        };
        about.open_at(Page::About);
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(900.0, 900.0))
            .with_context_setup(crate::theme::apply)
            .build_ui_state(|ui, about: &mut AboutUi| about.show(ui.ctx(), None), about);
        h.step();
        h.step();
        h.get_by_label("Low performance mode: about 30 frames a second, no animation");
    }

    #[test]
    fn an_extensions_line_about_this_machine_is_shown() {
        let h = harness(Page::About, Some("Signed in as a@example.org"));
        h.get_by_label("This machine");
        h.get_by_label("Signed in as a@example.org");
    }

    #[test]
    fn the_licence_page_states_the_terms_and_offers_the_source_and_the_text() {
        let h = harness(Page::Licence, None);
        h.get_by_label_contains("GNU Affero General Public License, version 3 only");
        h.get_by_label_contains("ABSOLUTELY NO WARRANTY");
        h.get_by_label(SOURCE_URL);
        h.get_by_label("Latest official release");
        h.get_by_label(RELEASE_URL.trim_start_matches("https://"));
        h.get_by_label("Plugins can be closed source");
        h.get_by_label_contains("contain no AGPL-covered editor code");
        h.get_by_label_contains("available to every recipient under AGPLv3");
        h.get_by_label_contains("publish the full source");
        h.get_by_label_contains("entire application must be open source under AGPLv3");
        h.get_by_label_contains("free download of its complete source");
        h.get_by_label_contains("Optional extensions may have their own licences.");
        h.get_by_label_contains("Full licence text");
        h.get_by_label_contains("Third-party notices");
        assert!(h.query_by_label_contains("proprietary").is_none(), "nothing on the Licence page calls it proprietary");
    }

    #[test]
    fn the_full_licence_plugin_exception_and_notices_can_be_read_offline() {
        for (heading, title) in [
            ("Full licence text", "GNU AFFERO GENERAL PUBLIC LICENSE"),
            ("Plugin exception (AGPL section 7)", "LlandowEditor Plugin Exception"),
            ("Third-party notices", "# Third-party notices"),
        ] {
            let mut h = harness(Page::Licence, None);
            assert!(h.query_by_label_contains(title).is_none(), "{heading} closed at first");
            h.get_by_label_contains(heading).scroll_to_me();
            h.run();
            h.get_by_label_contains(heading).click();
            h.run();
            h.get_by_label_contains(title);
        }
    }

    #[test]
    fn the_licence_text_and_the_notices_are_in_the_program() {
        assert!(LICENCE_TEXT.contains("GNU AFFERO GENERAL PUBLIC LICENSE"));
        assert!(LICENCE_TEXT.contains("Version 3, 19 November 2007"));
        assert!(THIRD_PARTY.starts_with("# Third-party notices"));
        assert!(SOURCE_URL.starts_with("https://") && SOURCE_URL.ends_with("/updates/"));
    }

    #[test]
    fn the_texts_the_pages_are_made_of_do_not_call_it_proprietary() {
        // The page texts are in this file's strings; the full licence and the
        // notices are quoted from other works and are not ours to change.
        let src = include_str!("about_ui.rs");
        let ours = &src[..src.find("#[cfg(test)]").unwrap()];
        assert!(!ours.to_lowercase().contains("proprietary"));
    }
}
