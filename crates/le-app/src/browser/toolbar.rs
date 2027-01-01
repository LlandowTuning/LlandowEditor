//! Project commands, search and column filters.
use super::{Action, Browser, ListOptions, WorkspaceActions, value_label};
use crate::chrome::{icon, semibold};
use crate::kit::{TabItem, command, glyph, icon_button, tabs};
use crate::theme::pal;
use eframe::egui;
use le_core::index::{ColumnFilter, Tab};
use std::path::PathBuf;

const EXPORT_LIST: &str = "Export list as CSV…";
const BATCH_EXPORT: &str = "Batch export…";
const SEARCH_VERSIONS: &str = "Search versions…";
const UPDATE_PROJECTS: &str = "Update projects…";

// Match the icon and horizontal padding in kit::command. Measure at the user's font size.
fn button_width(ui: &egui::Ui, label: &str) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    ui.painter().layout_no_wrap(label.to_string(), font, pal().ink).size().x + 40.0
}

fn recent_projects(ui: &mut egui::Ui, paths: &[PathBuf]) -> Option<PathBuf> {
    let mut selected = None;
    let button = command(ui, icon::HISTORY, "Recent projects", false, !paths.is_empty());
    if paths.is_empty() {
        button.on_hover_text("No recently opened projects");
        return None;
    }
    egui::Popup::menu(&button).show(|ui| {
        ui.set_min_width(200.);
        ui.set_max_width(420.);
        for path in paths {
            let name = path.file_stem().unwrap_or(path.as_os_str()).to_string_lossy();
            if ui.add(egui::Button::new(name.as_ref()).truncate()).on_hover_text(path.display().to_string()).clicked() {
                selected = Some(path.clone());
                ui.close();
            }
        }
    });
    selected
}

/// `binaries` is set when a folder of binaries is wanted, which the project
/// list does itself. `None` while there is no projects folder to import into.
fn import_menu(ui: &mut egui::Ui, services: Option<&str>, binaries: Option<&mut bool>) -> Option<Action> {
    let mut selected = None;
    let button = command(ui, icon::IMPORT_PROJECT, "Import project…", false, true);
    egui::Popup::menu(&button).align(egui::RectAlign::BOTTOM_END).show(|ui| {
        ui.set_min_width(button.rect.width());
        let folder = ui
            .add_enabled(binaries.is_some(), egui::Button::new("Folder of binaries…"))
            .on_hover_text("Sort the ECU files of a folder into projects. The plan is shown first, and nothing is sent.")
            .on_disabled_hover_text("Choose a projects folder first.");
        if folder.clicked()
            && let Some(wanted) = binaries
        {
            *wanted = true;
            ui.close();
        }
        let mut item = |label: &str, hint: &str, action| {
            if ui.button(label).on_hover_text(hint).clicked() {
                selected = Some(action);
                ui.close();
            }
        };
        item("WinOLS projects (.ols)…", "Import one or more files as separate projects.", Action::ImportOls);
        item("WinOLS folder…", "Import every .ols file in a folder and its subfolders. It asks before sending.", Action::ImportOlsFolder);
        item("Project folder (.ltproj)…", "Copy an existing project folder into this library", Action::Import);
        item("Project file (.ltpack)…", "Check a project saved as one file and copy it into this library", Action::ImportPack);
        item("LOW/HIGH chip files…", "Create a project from a pair of raw chip files", Action::NewChips);
        if let Some(name) = services {
            item("Flash container…", &format!("Extract binary files from a flash container with {name}"), Action::OpenContainer);
        }
    });
    selected
}

impl Browser {
    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui, can_close: bool, workspace: Option<WorkspaceActions<'_>>) -> Action {
        let p = pal();
        let mut action = Action::Nothing;
        egui::Panel::top("browser-top").frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin::symmetric(12, 8))).show(
            ui,
            |ui| {
                action = self.project_buttons(ui, can_close, workspace);
                ui.add_space(6.0);
                self.show_import_result(ui);
                if let Some(message) = &self.restore_hint {
                    let dismiss = ui.horizontal_top(|ui| {
                        let close = icon_button(ui, icon::CLOSE, "Dismiss restore instructions", true, false);
                        crate::kit::notice(ui, icon::CHECK, p.success(), message);
                        close.clicked()
                    });
                    if dismiss.inner {
                        self.restore_hint = None;
                    }
                }
                self.search_row(ui);
                self.active_filters(ui);
                if let Some(message) = &self.scan_problem {
                    ui.colored_label(ui.visuals().warn_fg_color, message);
                }
                if let Some(p) = &self.problem {
                    ui.colored_label(ui.visuals().error_fg_color, p);
                }
                ui.add_space(4.0);
            },
        );
        action
    }

    fn show_import_result(&mut self, ui: &mut egui::Ui) {
        let Some(result) = &mut self.import_result else { return };
        let (mark, ink) = if result.problem.is_some() { (icon::WARNING, pal().warning()) } else { (icon::CHECK, pal().success()) };
        let mut dismiss = false;
        let mut restore = None;
        egui::Frame::new().fill(ink.gamma_multiply(0.1)).corner_radius(6.0).inner_margin(egui::Margin::symmetric(8, 3)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y.max(28.));
            ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                dismiss = icon_button(ui, icon::CLOSE, "Dismiss import result", true, false).clicked();
                if result.previous_filters.is_some() && ui.button("Restore filters").clicked() {
                    restore = result.previous_filters.take();
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(16., 18.), egui::Sense::hover());
                    glyph(ui, rect.center(), mark, 12., ink);
                    ui.add(egui::Label::new(egui::RichText::new(&result.summary).strong().color(ink)).truncate())
                        .on_hover_text(&result.summary);
                });
            });
            if let Some(problem) = &result.problem {
                let line = ui.text_style_height(&egui::TextStyle::Body);
                egui::ScrollArea::vertical()
                    .id_salt("project-import-errors")
                    .max_height((ui.ctx().content_rect().height() * 0.18).clamp(line, line * 5.))
                    .min_scrolled_height(line)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(problem).wrap());
                    });
            }
        });
        if let Some((tab, query, filters)) = restore {
            self.tab = tab;
            self.query = query;
            self.set_filters(filters);
            self.layout_changed = true;
        }
        if dismiss {
            self.clear_import_result();
        }
    }

    fn project_buttons(&mut self, ui: &mut egui::Ui, can_close: bool, workspace: Option<WorkspaceActions<'_>>) -> Action {
        let p = pal();
        let mut action = Action::Nothing;
        ui.horizontal_wrapped(|ui| {
            if can_close && icon_button(ui, icon::BACK, "Back to editor", true, false).on_hover_text("Back to the editor").clicked() {
                action = Action::Close;
            }
            let (tile, _) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::hover());
            ui.painter().rect_filled(tile, 6.0, p.accent);
            glyph(ui, tile.center(), icon::PROJECT, 18.0, p.on_accent);
            let title = if self.live { "Open projects" } else { "Projects" };
            ui.add(egui::Label::new(egui::RichText::new(title).font(semibold(18.0)).color(p.ink)).selectable(false));
            ui.add_space(6.0);
            if self.live {
                // One page, two ways to list what is open.
                if crate::workspace::view_switch(ui, false) == Some(true) {
                    action = Action::ManageWindows;
                }
                return;
            }
            let gap = ui.spacing().item_spacing.x;
            match &self.root {
                Some(r) => {
                    let reserve = workspace.as_ref().map_or(0., |_| button_width(ui, "Recent projects") + gap);
                    if folder_chip(ui, &r.display().to_string(), reserve).clicked() {
                        action = Action::ChooseRoot;
                    }
                }
                None => {
                    ui.weak("No projects folder chosen");
                }
            }
            if let Some(actions) = &workspace
                && let Some(path) = recent_projects(ui, actions.recent)
            {
                action = Action::OpenRecent(path);
            }
            let services = workspace.and_then(|actions| actions.online_services);
            let actions_width = ["Import project…", "New project…"].iter().map(|s| button_width(ui, s) + gap).sum::<f32>()
                + if self.root.is_some() { 90.0 + gap } else { 0.0 };
            if ui.available_size_before_wrap().x < actions_width {
                ui.end_row();
                ui.set_row_height(ui.spacing().interact_size.y);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true), |ui| {
                let mut binaries = false;
                if let Some(import) = import_menu(ui, services, self.root.is_some().then_some(&mut binaries)) {
                    action = import;
                }
                if binaries {
                    self.import_binaries(ui.ctx());
                }
                if command(ui, icon::NEW_PROJECT, "New project…", true, true)
                    .on_hover_text("Choose an ECU file or several versions and an optional CSV or LTDef map list.")
                    .clicked()
                {
                    action = Action::NewProject;
                }
                if self.root.is_some()
                    && icon_button(ui, icon::REFRESH, "Refresh", self.refreshing.is_none(), false)
                        .on_hover_text("Look for new and changed projects")
                        .clicked()
                {
                    self.refresh();
                }
                if self.root.is_some()
                    && icon_button(ui, icon::DELETE, "Deleted projects…", true, false)
                        .on_hover_text("Deleted projects: restore them, or delete them permanently")
                        .clicked()
                {
                    self.open_deleted(ui.ctx());
                }
                if self.root.is_some()
                    && icon_button(ui, icon::SAVE, "Backup…", true, false)
                        .on_hover_text("Backup: back up the whole projects folder to another disk, check the backup, or restore from it")
                        .clicked()
                {
                    action = Action::Backup;
                }
            });
        });
        action
    }

    fn search_row(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        ui.horizontal_wrapped(|ui| {
            self.rows();
            let items: Vec<TabItem<'_, Tab>> = Tab::ALL
                .into_iter()
                .zip(self.tab_counts)
                .map(|(t, n)| TabItem { warn: t == Tab::Problems, ..TabItem::new(t, t.label()).count(n) })
                .collect();
            if let Some(tab) = tabs(ui, self.tab, &items) {
                self.tab = tab;
                self.rows_stale = true;
            }
            ui.add_space(6.0);
            let search_id = egui::Id::unique("browser-search");
            let focused = ui.memory(|m| m.has_focus(search_id));
            let line = if focused { egui::Stroke::new(1.5, p.accent) } else { egui::Stroke::new(1.0, p.border) };
            // Keep the two search icons, padding and the two list buttons together.
            let gap = ui.spacing().item_spacing.x;
            let controls = 56.0 + gap * 2.0 + button_width(ui, "Columns…") + button_width(ui, EXPORT_LIST);
            if ui.available_size_before_wrap().x < controls + 140.0 {
                ui.end_row();
                ui.set_row_height(ui.spacing().interact_size.y);
            }
            let width = (ui.available_size_before_wrap().x - controls).clamp(140.0, 340.0);
            egui::Frame::new().fill(p.field).stroke(line).corner_radius(4.0).inner_margin(egui::Margin::symmetric(6, 3)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 20.0), egui::Sense::hover());
                glyph(ui, r.center(), icon::FIND, 12.0, p.muted);
                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .id(search_id)
                        .frame(egui::Frame::NONE)
                        .hint_text("Search name, plate, make, engine, ECU…")
                        .desired_width(width),
                );
                if std::mem::take(&mut self.focus_search) {
                    search.request_focus();
                }
                if search.changed() {
                    self.rows_stale = true;
                }
                // The cross keeps its place, so the box does not change size as it comes and goes.
                let (r, clear) = ui.allocate_exact_size(
                    egui::vec2(16.0, 20.0),
                    if self.query.is_empty() { egui::Sense::hover() } else { egui::Sense::click() },
                );
                if !self.query.is_empty() {
                    clear.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear search"));
                    glyph(ui, r.center(), icon::CLOSE, 9.0, if clear.hovered() { p.ink } else { p.muted });
                    if clear.on_hover_text("Clear the search").clicked() {
                        self.query.clear();
                        self.rows_stale = true;
                        self.focus_search = true;
                    }
                }
            });
            if command(ui, icon::COLUMNS, "Columns…", false, true)
                .on_hover_text("Choose which project details show as columns, their order, and how they look")
                .clicked()
            {
                self.open_columns_dialog();
            }
            let listed = !self.rows().is_empty();
            if command(ui, icon::DOCUMENT, EXPORT_LIST, false, listed)
                .on_hover_text("Save the projects as listed, with all their details, for a spreadsheet")
                .on_disabled_hover_text("No projects are listed")
                .clicked()
            {
                self.export_list();
            }
            // The library tools take a row of their own where they would otherwise
            // be drawn over the list's buttons (a narrow window, a wide font).
            let tools = [BATCH_EXPORT, SEARCH_VERSIONS, UPDATE_PROJECTS].map(|label| button_width(ui, label)).iter().sum::<f32>() + gap * 2.0;
            if ui.available_size_before_wrap().x < tools {
                ui.end_row();
                ui.set_row_height(ui.spacing().interact_size.y);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // The library tools work across every project: apart from the list's own search.
                let library = self.live || self.root.is_some();
                if command(ui, icon::DOCUMENT, BATCH_EXPORT, false, library)
                    .on_hover_text("Export versions of several projects in one go")
                    .clicked()
                {
                    self.open_library(ui.ctx(), true);
                }
                if command(ui, icon::VERSIONS, SEARCH_VERSIONS, false, library)
                    .on_hover_text("Search the versions inside every project, not only the project list")
                    .clicked()
                {
                    self.open_library(ui.ctx(), false);
                }
                if command(ui, icon::CHECK, UPDATE_PROJECTS, false, library)
                    .on_hover_text("Check and update the listed projects in one pass, after a preview")
                    .clicked()
                {
                    self.update_projects(ui.ctx());
                }
                let font = egui::TextStyle::Small.resolve(ui.style());
                // The fingerprint pass follows a refresh and is shown in the same place.
                let fingerprinting = self.fingerprinting();
                let fits = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), p.muted).size().x + 28.0 <= ui.available_width();
                let long = fingerprinting.map(|left| format!("{} · fingerprinting, {} left", self.status, super::fingerprints::projects(left)));
                // Without room for both, the list's own state is the one to show.
                let status = long.filter(|text| fits(text)).unwrap_or_else(|| self.status.clone());
                if fits(&status) {
                    let label = ui.add(egui::Label::new(egui::RichText::new(status).small().color(p.muted)).selectable(false));
                    if fingerprinting.is_some() {
                        label.on_hover_text(
                            "Each saved image is read once, so that Search versions finds duplicates and similar images without opening every project.",
                        );
                    }
                    if self.refreshing.is_some() || fingerprinting.is_some() {
                        ui.add(egui::Spinner::new().size(12.0));
                    }
                }
            });
        });
    }

    fn active_filters(&mut self, ui: &mut egui::Ui) {
        if self.filters.is_empty() {
            return;
        }
        let mut remove = None;
        let mut clear = false;
        let total = self.index.entries.len();
        let shown = self.rows().len();
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!("Showing {shown} of {total}. Filters:"));
            for f in &self.filters {
                if ui.button(format!("{} ×", filter_summary(f, self.options))).on_hover_text("Remove this filter").clicked() {
                    remove = Some(f.column);
                }
            }
            if ui.button("Clear filters").clicked() {
                clear = true;
            }
        });
        if clear {
            self.clear_filters();
        } else if let Some(c) = remove {
            self.put_filter(ColumnFilter::new(c));
        }
    }
}

/// What a filter chip says, e.g. `Make: Audi, BMW`.
fn filter_summary(f: &ColumnFilter, options: ListOptions) -> String {
    let mut parts = Vec::new();
    if !f.values.is_empty() {
        let shown: Vec<String> = f.values.iter().take(3).map(|v| value_label(f.column, v, options)).collect();
        let more = f.values.len().saturating_sub(3);
        parts.push(if more > 0 { format!("{} and {more} more", shown.join(", ")) } else { shown.join(", ") });
    }
    if !f.contains.trim().is_empty() {
        parts.push(format!("contains \"{}\"", f.contains.trim()));
    }
    format!("{}: {}", f.column.label(), parts.join(", "))
}

/// The projects folder as a chip; a click chooses another.
fn folder_chip(ui: &mut egui::Ui, path: &str, reserve: f32) -> egui::Response {
    let p = pal();
    // A long path keeps its end, the part that says which folder it is.
    let count = path.chars().count();
    let shown = if count > 48 { format!("…{}", path.chars().skip(count - 46).collect::<String>()) } else { path.to_string() };
    let font = egui::TextStyle::Body.resolve(ui.style());
    let text_w = ui.painter().layout_no_wrap(shown.clone(), font.clone(), p.ink).size().x;
    let width = (text_w + 56.0).min((ui.available_size_before_wrap().x - reserve).max(96.0));
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 26.0), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Change folder…"));
    let fill = if resp.is_pointer_button_down_on() {
        p.pressed_flat
    } else if resp.hovered() {
        p.hover_flat
    } else {
        p.face
    };
    ui.painter().rect_filled(rect, 13.0, fill);
    glyph(ui, rect.left_center() + egui::vec2(17.0, 0.0), icon::FOLDER_OPEN, 13.0, p.accent);
    let clip = rect.shrink2(egui::vec2(26.0, 0.0));
    ui.painter().with_clip_rect(clip).text(clip.right_center() - egui::vec2(0.0, 0.5), egui::Align2::RIGHT_CENTER, shown, font, p.ink);
    glyph(ui, rect.right_center() - egui::vec2(14.0, 0.0), icon::DOWN, 8.0, p.muted);
    resp.on_hover_text(format!("Projects folder: {path}\nClick to choose another."))
}
