//! The start window: shown when no projects folder has been chosen yet, or
//! after a project could not be opened. With a projects folder, the editor
//! starts in the project list instead.
//! The file dialogs themselves are in `main.rs`; this only draws and reports
//! which button was pressed, so it can be tested without a desktop.
//! Below the buttons, the projects opened lately.

use std::path::PathBuf;

use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Browse,
    NewProject,
    NewChips,
    ImportOls,
    ImportOlsFolder,
    ImportProject,
    TestData,
    Sample,
    /// The recent project at this place in the list.
    Recent(usize),
}

/// Draw the start window. `problem` is shown under the heading when the last
/// attempt failed; `recent` lists the projects opened lately, newest first.
pub fn show(ui: &mut egui::Ui, problem: Option<&str>, recent: &[PathBuf]) -> Option<Choice> {
    let mut choice = None;
    use crate::chrome::icon;
    use crate::kit::command;
    let p = crate::theme::pal();
    egui::CentralPanel::default().frame(egui::Frame::new().fill(p.face)).show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(48.0);
            ui.vertical_centered(|ui| {
                // The same card the Workspace pages are drawn on.
                egui::Frame::new()
                    .fill(p.surface)
                    .stroke(egui::Stroke::new(1.0, p.line))
                    .corner_radius(8.0)
                    .inner_margin(egui::Margin::symmetric(28, 22))
                    .show(ui, |ui| {
                        ui.set_width(420.0_f32.min(ui.available_width()));
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;
                            let (tile, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
                            ui.painter().rect_filled(tile, 8.0, p.accent);
                            le_ui::ribbon::paint_icon(ui, tile.center(), icon::APP, 22.0, p.on_accent);
                            ui.heading("LlandowEditor");
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(
                                        "Projects live in one projects folder. Open one from the list, start one from a .bin, or import one.",
                                    )
                                    .color(p.muted),
                                )
                                .wrap(),
                            );
                            if let Some(problem) = problem {
                                ui.colored_label(ui.visuals().error_fg_color, problem);
                            }
                            ui.add_space(8.0);
                            if command(ui, icon::PROJECT, "Projects…", true, true).clicked() {
                                choice = Some(Choice::Browse);
                            }
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("Start a project").small().color(p.muted));
                            if command(ui, icon::NEW_PROJECT, "New project from a .bin…", false, true).clicked() {
                                choice = Some(Choice::NewProject);
                            }
                            if command(ui, icon::DUAL_CHIP, "New from LOW/HIGH files…", false, true).clicked() {
                                choice = Some(Choice::NewChips);
                            }
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("Import").small().color(p.muted));
                            if command(ui, icon::IMPORT, "Import WinOLS…", false, true).clicked() {
                                choice = Some(Choice::ImportOls);
                            }
                            if command(ui, icon::IMPORT, "Import WinOLS folder…", false, true).clicked() {
                                choice = Some(Choice::ImportOlsFolder);
                            }
                            if command(ui, icon::IMPORT_PROJECT, "Import a project…", false, true).clicked() {
                                choice = Some(Choice::ImportProject);
                            }
                            ui.add_space(8.0);
                            if ui.link("Open a sample project").on_hover_text(crate::project::sample::HINT).clicked() {
                                choice = Some(Choice::Sample);
                            }
                            if ui.link("Open test data instead (8 MiB, not saved)").clicked() {
                                choice = Some(Choice::TestData);
                            }
                            if !recent.is_empty() {
                                ui.add_space(8.0);
                                ui.separator();
                                ui.label(egui::RichText::new("Recent projects").strong());
                                for (i, path) in recent.iter().enumerate() {
                                    let name =
                                        path.file_stem().map_or_else(|| path.display().to_string(), |s| s.to_string_lossy().into_owned());
                                    if ui.link(name).on_hover_text(path.display().to_string()).clicked() {
                                        choice = Some(Choice::Recent(i));
                                    }
                                }
                            }
                        });
                    });
            });
        });
    });
    choice
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn each_button_reports_its_choice() {
        for (label, expected) in [
            ("Projects…", Choice::Browse),
            ("New project from a .bin…", Choice::NewProject),
            ("New from LOW/HIGH files…", Choice::NewChips),
            ("Import WinOLS…", Choice::ImportOls),
            ("Import WinOLS folder…", Choice::ImportOlsFolder),
            ("Import a project…", Choice::ImportProject),
            ("Open a sample project", Choice::Sample),
            ("Open test data instead (8 MiB, not saved)", Choice::TestData),
            ("Golf", Choice::Recent(0)),
            ("Astra", Choice::Recent(1)),
        ] {
            let mut h = Harness::builder().with_size([900.0, 760.0]).with_context_setup(crate::theme::apply).build_ui_state(
                |ui, got: &mut Option<Choice>| {
                    if let Some(c) = show(
                        ui,
                        Some("D:\\x.ltproj is not an LlandowEditor project"),
                        &["C:/P/Golf.ltproj".into(), "C:/P/Astra.ltproj".into()],
                    ) {
                        *got = Some(c);
                    }
                },
                None,
            );
            h.run();
            h.get_by_label("D:\\x.ltproj is not an LlandowEditor project");
            h.get_by_label(label).click();
            h.run();
            assert_eq!(*h.state(), Some(expected), "{label}");
        }
    }

    #[cfg(feature = "render-tests")]
    #[test]
    fn render_start_window() {
        let out = std::env::var_os("LT_RENDER_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let mut h = Harness::builder().with_size([900.0, 760.0]).with_context_setup(crate::theme::apply).build_ui(|ui| {
            show(ui, None, &["C:/P/Golf.ltproj".into(), "C:/P/Astra.ltproj".into()]);
        });
        h.run();
        h.render().expect("a graphics adapter").save(out.join("start-window.png")).unwrap();
    }
}
