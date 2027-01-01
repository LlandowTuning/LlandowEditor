//! The selected project's preview and its version picker.
use super::preview::{Facts, Location};
use super::{Action, Browser, Editing, ListOptions, empty_state};
use crate::chrome::{icon, semibold};
use crate::kit::{chip, command, glyph, icon_button, plain_time};
use crate::project::details::{IMPORT_SOURCE, IMPORTED_BY};
use crate::project::versions::{editor_action, fit_editor_commands};
use crate::theme::pal;
use crate::workspace::OpenEditor;
use eframe::egui;
use le_core::index::{self, Column, Entry, keys};
use le_core::project::attachments::Attachment;
use le_core::project::{Summary, SummaryVersion};
use std::path::Path;

impl Browser {
    pub(super) fn details(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let Some(e) = self.selected_entry() else {
            ui.add_space(ui.available_height() * 0.25);
            empty_state(
                ui,
                icon::INFO,
                "No project selected",
                "Select a project to see its versions and details.\nDouble-click or press Enter to open it.",
            );
            return None;
        };
        let p = pal();
        let path = self.entry_path(e)?;
        let has_summary = e.summary.is_some();
        let known = self.indexed_location(&path);
        let location = self.preview.update(ui.ctx(), &path, self.open_here.as_deref(), &self.open_elsewhere, has_summary, known);
        let editor_root = match location {
            Location::Here => self.open_here.as_deref(),
            Location::Elsewhere(i) => self.open_elsewhere.get(i).map(|root| root.as_path()),
            Location::Closed => None,
        };
        let facts = self.preview.facts();
        let another_window = self.open_here.is_some();
        let options = self.options;
        let mut delete = false;
        let mut edit = false;
        let e = self.selected_entry()?;
        let mut open = None;
        let mut at_version = self.at_version.clone();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // Room for the scroll bar beside the cards.
            ui.set_width(ui.available_width() - 10.0);
            ui.spacing_mut().item_spacing.y = 8.0;

            heading(ui, e, &path);
            // What can be done with it.
            ui.horizontal_wrapped(|ui| {
                let show_status = ui.available_width() >= 390.0;
                if matches!(location, Location::Elsewhere(_)) {
                    if command(ui, icon::NEW_WINDOW, "Show its window", true, true).on_hover_text("Bring the window with this project to the front").clicked() {
                        open = Some(Action::ShowWindow(path.clone()));
                    }
                    if show_status && !self.live {
                        chip(ui, icon::NEW_WINDOW, "Open elsewhere", p.accent);
                    }
                } else if location == Location::Here {
                    if command(ui, icon::BACK, "Back to it", true, true).on_hover_text("Back to the editor, where this project is open").clicked() {
                        open = Some(Action::Close);
                    }
                    if show_status {
                        chip(ui, icon::CHECK, "Open here", p.accent);
                    }
                } else {
                    if command(ui, icon::OPEN, "Open", true, true).on_hover_text("Open the project  (Enter, or double-click it in the list)").clicked() {
                        open = Some(Action::Open(path.clone()));
                    }
                    let tip = if another_window {
                        "Open in a new window: a new editor window for this project, beside this one; this window keeps its project. Each has its own maps and undo, and Compare with… can line the two up."
                    } else {
                        "Open in a new window: for when this window already has a project open."
                    };
                    if !self.workspace && icon_button(ui, icon::NEW_WINDOW, "Open in a new window", another_window, false).on_hover_text(tip).clicked() {
                        open = Some(Action::OpenNewWindow(path.clone()));
                    }
                }
                if icon_button(ui, icon::EDIT, "Properties…", e.summary.is_some(), false).on_hover_text("Properties: vehicle, engine, ECU, client and notes, without opening the project").clicked() {
                    edit = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.live {
                        if command(ui, icon::CLOSE, "Close project", false, true).on_hover_text("Review and close all editors for this project").clicked() {
                            open = Some(Action::CloseProject(path.clone()));
                        }
                    } else if icon_button(ui, icon::DELETE, "Delete…", true, true).on_hover_text("Delete: move the project to Deleted projects").clicked() {
                        delete = true;
                    }
                });
            });
            overview(ui, e);
            let Some(s) = &e.summary else { return };
            let linked = facts.ok().flatten().map_or(&[][..], |f| f.linked.as_slice());
            if let Some(action) = version_choices(ui, s, &mut at_version, &path, editor_root, self, linked) {
                open = Some(action);
            }
            if let Ok(Some(facts)) = facts {
                let count = facts.linked.iter().filter(|a| a.is_project_log()).count();
                card(ui, icon::CHART, "Data logs", &count.to_string(), |ui| {
                    if let Some(request) = crate::project::logs::list(ui, &path, s, &facts.linked, at_version.as_deref(), None, true) {
                        open = Some(Action::ProjectLog(Box::new(request)));
                    }
                });
            }
            properties(ui, e, s, facts.ok().flatten(), options);
            match facts {
                Ok(Some(facts)) => {
                    checksums(ui, facts);
                    attachments(ui, s, &facts.linked);
                }
                Ok(None) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.weak("Loading project details…");
                    });
                }
                Err(reason) => { ui.colored_label(p.warning(), reason); }
            }
            let notes = e.property(keys::NOTES);
            if !notes.is_empty() {
                card(ui, icon::NOTE, "Notes", "", |ui| {
                    ui.add(egui::Label::new(notes).wrap());
                });
            }
            ui.add_space(8.0);
        });
        self.at_version = at_version;
        if delete {
            self.confirm_delete = self.selected.clone();
        }
        if edit
            && let (Some(rel), Some(props)) =
                (self.selected.clone(), self.selected_entry().and_then(|e| e.summary.as_ref()).map(|s| s.properties.clone()))
        {
            let details = crate::project::details::Details::from_properties(&props);
            self.editing = Some(Editing { rel, initial: details.values.clone(), details });
        }
        open
    }
}

fn heading(ui: &mut egui::Ui, e: &Entry, path: &Path) {
    let p = pal();
    ui.horizontal(|ui| {
        let (tile, _) = ui.allocate_exact_size(egui::vec2(44.0, 44.0), egui::Sense::hover());
        ui.painter().rect_filled(
            tile,
            8.0,
            if e.problem.is_some() { crate::theme::pal().warning().gamma_multiply(0.15) } else { p.checked },
        );
        if e.problem.is_some() {
            glyph(ui, tile.center(), icon::WARNING, 20.0, crate::theme::pal().warning());
        } else {
            glyph(ui, tile.center(), icon::CAR, 20.0, p.accent);
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(egui::Label::new(egui::RichText::new(e.name()).font(semibold(17.0)).color(p.ink)).truncate()).on_hover_text(e.name());
            let car = [keys::MAKE, keys::MODEL].map(|k| e.property(k)).into_iter().filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" ");
            let ecu = [keys::ECU_MAKER, keys::ECU_MODEL]
                .map(|k| e.property(k))
                .into_iter()
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let line = [car.as_str(), e.property(keys::ENGINE_CODE), ecu.as_str(), e.property(keys::LICENCE_PLATE)]
                .into_iter()
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join("  ·  ");
            if !line.is_empty() {
                ui.add(egui::Label::new(egui::RichText::new(&line).color(p.muted)).truncate()).on_hover_text(&line);
            }
            let folder = path.display().to_string();
            ui.add(egui::Label::new(egui::RichText::new(&e.rel_path).small().color(p.muted.gamma_multiply(0.8))).truncate())
                .on_hover_text(folder);
        });
    });
}

fn overview(ui: &mut egui::Ui, e: &Entry) {
    let p = pal();
    if let Some(problem) = &e.problem {
        egui::Frame::new()
            .fill(crate::theme::pal().warning().gamma_multiply(0.12))
            .corner_radius(6.0)
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
                    glyph(ui, r.center(), icon::WARNING, 14.0, crate::theme::pal().warning());
                    ui.add(egui::Label::new(egui::RichText::new(problem).color(crate::theme::pal().warning())).wrap());
                });
            });
    }
    let Some(s) = &e.summary else { return };

    // The figures asked for most, without reading down the cards.
    let size: u64 = s.elements.iter().map(|el| el.length).sum();
    egui::Frame::new()
        .fill(p.surface)
        .stroke(egui::Stroke::new(1.0, p.line))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.columns(3, |cols| {
                stat(&mut cols[0], icon::VERSIONS, "Versions", &s.versions.len().to_string(), "");
                stat(&mut cols[1], icon::DOCUMENT, "File size", &round_size(size), &format!("{size:#X} ({size} bytes)"));
                stat(&mut cols[2], icon::CALENDAR, "Modified", &Column::Modified.text(e), "");
            });
        });
}

fn version_choices(
    ui: &mut egui::Ui,
    s: &Summary,
    at_version: &mut Option<String>,
    path: &Path,
    editor_root: Option<&Path>,
    browser: &Browser,
    files: &[Attachment],
) -> Option<Action> {
    let mut counts = std::collections::HashMap::<&str, usize>::new();
    for id in files.iter().filter(|a| a.is_project_log()).filter_map(|a| a.version_id.as_deref()) {
        *counts.entry(id).or_default() += 1;
    }
    let p = pal();
    let mut open = None;
    let editor = |id: &str| browser.open_editors.iter().find(|e| e.root == editor_root.unwrap_or(path) && e.version_id == id);
    if at_version.as_ref().is_some_and(|id| !s.versions.iter().any(|v| &v.version_id == id)) {
        *at_version = None;
    }
    card(ui, icon::VERSIONS, "Versions", &s.versions.len().to_string(), |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (depth, v) in index::version_tree(s) {
            let chosen = at_version.as_deref() == Some(v.version_id.as_str());
            let original = v.version_id == s.original_version_id;
            let r = version_row(
                ui,
                v,
                depth,
                chosen,
                original,
                editor(&v.version_id),
                counts.get(v.version_id.as_str()).copied().unwrap_or_default(),
            );
            if r.clicked() {
                *at_version = if chosen { None } else { Some(v.version_id.clone()) };
            }
            if r.double_clicked() {
                open = Some(Action::OpenAt(path.to_owned(), v.version_id.clone()));
            }
        }
        ui.add_space(4.0);
        let chosen = at_version.as_ref();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            if let Some(id) = chosen {
                let (label, tip) = editor_action(editor(id).is_some());
                fit_editor_commands(ui, label, false);
                if command(ui, icon::NEW_WINDOW, label, true, true).on_hover_text(tip).clicked() {
                    open = Some(Action::OpenVersionWindow(path.to_owned(), id.clone()));
                }
            }
            if !browser.workspace && editor_root.is_none() {
                let hint = if chosen.is_some() { "Open this version in the current editor" } else { "Choose a version above first" };
                if command(ui, icon::VERSIONS, "Open at this version", false, chosen.is_some()).on_hover_text(hint).clicked() {
                    open = chosen.map(|id| Action::OpenAt(path.to_owned(), id.clone()));
                }
            }
            if chosen.is_none() {
                ui.add(egui::Label::new(egui::RichText::new("Select a version or double-click to open it.").small().color(p.muted)).wrap());
            }
        });
    });
    open
}

fn version_row(
    ui: &mut egui::Ui,
    v: &SummaryVersion,
    depth: usize,
    chosen: bool,
    original: bool,
    editor: Option<&OpenEditor>,
    log_count: usize,
) -> egui::Response {
    let p = pal();
    let height = if v.notes.is_empty() { 26.0 } else { 42.0 };
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, v.name.as_str()));
    if chosen {
        ui.painter().rect_filled(rect, 4.0, p.checked);
    } else if r.hovered() {
        ui.painter().rect_filled(rect, 4.0, p.hover_flat);
    }
    let left = rect.left() + 8.0 + depth as f32 * 16.0;
    let mid = rect.top() + 13.0;
    let painter = ui.painter().with_clip_rect(rect);
    if depth > 0 {
        // The elbow from the version it was made from.
        let line = egui::Stroke::new(1.0, p.border);
        painter.line_segment([egui::pos2(left - 9.0, rect.top()), egui::pos2(left - 9.0, mid)], line);
        painter.line_segment([egui::pos2(left - 9.0, mid), egui::pos2(left - 2.0, mid)], line);
    }
    let dot = if chosen { p.accent } else { p.muted };
    if original {
        painter.circle_filled(egui::pos2(left + 5.0, mid), 4.0, dot);
    } else {
        painter.circle_stroke(egui::pos2(left + 5.0, mid), 3.5, egui::Stroke::new(1.5, dot));
    }
    let (label, colour) = match editor {
        Some(e) if e.dirty => ("Open · modified".to_owned(), p.warning()),
        Some(_) => ("Open".to_owned(), p.accent),
        None => (plain_time(&v.created_at), p.muted),
    };
    let label = match log_count {
        0 => label,
        1 => format!("1 log · {label}"),
        n => format!("{n} logs · {label}"),
    };
    let date = painter.text(
        egui::pos2(rect.right() - 8.0, mid - 0.5),
        egui::Align2::RIGHT_CENTER,
        label,
        egui::FontId::proportional(11.0),
        colour,
    );
    let painter = painter.with_clip_rect(egui::Rect::from_min_max(rect.min, egui::pos2(date.left() - 8.0, rect.bottom())));
    let name = painter.text(egui::pos2(left + 16.0, mid - 0.5), egui::Align2::LEFT_CENTER, &v.name, semibold(13.0), p.ink);
    if original && v.name != "Original" {
        painter.text(
            egui::pos2(name.right() + 8.0, mid - 0.5),
            egui::Align2::LEFT_CENTER,
            "original",
            egui::FontId::proportional(11.0),
            p.muted,
        );
    }
    if !v.notes.is_empty() {
        ui.painter().with_clip_rect(rect.shrink2(egui::vec2(8.0, 0.0))).text(
            egui::pos2(left + 16.0, rect.top() + 31.0),
            egui::Align2::LEFT_CENTER,
            v.notes.lines().next().unwrap_or_default(),
            egui::FontId::proportional(11.0),
            p.muted,
        );
    }
    if v.notes.is_empty() { r } else { r.on_hover_text(&v.notes) }
}

fn properties(ui: &mut egui::Ui, e: &Entry, s: &Summary, facts: Option<&Facts>, options: ListOptions) {
    // Every property, grouped as the Properties tabs are, empty ones
    // shown too, so the project need not be opened to see what it is.
    for (group, list) in keys::GROUPS {
        let mark = match group {
            "Vehicle" => icon::CAR,
            "Engine" => icon::ENGINE,
            "ECU" => icon::CHIP,
            "Client" => icon::PERSON,
            _ => continue,
        };
        let filled = list.iter().filter(|(key, _)| !e.property(key).is_empty()).count();
        let items: Vec<Field<'_>> = list.iter().map(|(key, label)| Field::new(label, e.property(key))).collect();
        card(ui, mark, group, &format!("{filled} of {}", list.len()), |ui| fields(ui, &items));
    }
    // The user's own fields, and those the project brought from another computer.
    let mut own = crate::project::own_fields::get(ui.ctx()).keys();
    for key in le_core::index::own::keys_in(s.properties.keys()) {
        if !own.contains(&key) {
            own.push(key);
        }
    }
    if !own.is_empty() {
        let filled = own.iter().filter(|key| !e.property(key.property()).is_empty()).count();
        let items: Vec<Field<'_>> = own.iter().map(|key| Field::new(key.name(), e.property(key.property()))).collect();
        card(ui, icon::LIST, le_core::index::OWN_GROUP, &format!("{filled} of {}", own.len()), |ui| fields(ui, &items));
    }

    card(ui, icon::PROJECT, "Project", "", |ui| {
        let mut items: Vec<Field<'_>> = s
            .elements
            .iter()
            .map(|el| {
                Field::new(
                    &el.name,
                    if options.decimal_sizes { format!("{} bytes", el.length) } else { format!("{:#X} ({} bytes)", el.length, el.length) },
                )
            })
            .collect();
        if let Some(facts) = facts {
            items.push(Field { empty: "not identified", ..Field::new("Identification", facts.identity.clone().unwrap_or_default()) });
        }
        // Where the first file came from, who brought it in and when (UX-12).
        let source = e.property(IMPORT_SOURCE);
        // The project may have been made on another system: either kind of separator ends the folders.
        let file = source.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or(source).to_string();
        items.push(Field { empty: "not recorded", hover: Some(source.to_string()), ..Field::new("Imported from", file) });
        items.push(Field { empty: "not recorded", ..Field::new("Imported by", e.property(IMPORTED_BY)) });
        items.push(Field::new("Imported", plain_time(&s.created_at)));
        // Which build made and last saved the file (information only).
        if let Some(facts) = facts {
            items.push(Field { empty: "not recorded", ..Field::new("Created by", facts.created_by.clone().unwrap_or_default()) });
            items.push(Field { empty: "not recorded", ..Field::new("Written by", facts.written_by.clone().unwrap_or_default()) });
        }
        fields(ui, &items);
    });
}

fn checksums(ui: &mut egui::Ui, facts: &Facts) {
    let p = pal();
    let (mark, ink, text) = match &facts.checksum_blocks {
        Ok(0) => (icon::INFO, p.muted, "No checksum blocks defined. Exports are confirmed and recorded as unchecked.".to_string()),
        Ok(n) => (
            icon::CHECK,
            p.ink,
            format!("{n} checksum block{} defined (generic algorithms); checked when the project is open.", if *n == 1 { "" } else { "s" }),
        ),
        Err(e) => (icon::WARNING, crate::theme::pal().warning(), format!("checksums.json cannot be read: {e}")),
    };
    card(ui, icon::CALC, "Checksums", "", |ui| {
        ui.horizontal_top(|ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 18.0), egui::Sense::hover());
            glyph(ui, r.center(), mark, 11.0, ink);
            ui.add(egui::Label::new(egui::RichText::new(text).color(ink)).wrap());
        });
    });
}

fn attachments(ui: &mut egui::Ui, s: &Summary, linked: &[Attachment]) {
    let p = pal();
    let linked: Vec<_> = linked.iter().filter(|a| !a.is_project_log()).collect();
    card(ui, icon::ATTACH, "Linked files", &if linked.is_empty() { String::new() } else { linked.len().to_string() }, |ui| {
        if linked.is_empty() {
            ui.add(egui::Label::new(egui::RichText::new("No linked documents or photos.").color(p.muted)).wrap());
        }
        for a in linked {
            let on = match &a.version_id {
                None => "project".to_string(),
                Some(id) => {
                    s.versions.iter().find(|v| &v.version_id == id).map_or_else(|| "a deleted version".to_string(), |v| v.name.clone())
                }
            };
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 18.0), egui::Sense::hover());
                glyph(ui, r.center(), icon::DOCUMENT, 11.0, p.muted);
                ui.label(&a.file_name).on_hover_text(format!("{} bytes, added {}", a.length, plain_time(&a.added_at)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(on).small().color(p.muted)).truncate());
                });
            });
        }
    });
}

/// A file size as people say it (2 MB, 512 KB); the exact size goes in a tooltip.
pub(super) fn round_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    let tidy = |v: f64, unit: &str| if (v - v.round()).abs() < 0.05 { format!("{v:.0} {unit}") } else { format!("{v:.1} {unit}") };
    if bytes >= MB {
        tidy(bytes as f64 / MB as f64, "MB")
    } else if bytes >= KB {
        tidy(bytes as f64 / KB as f64, "KB")
    } else {
        format!("{bytes} bytes")
    }
}

/// One section of the details panel: an icon and a title over its contents.
fn card(ui: &mut egui::Ui, icon: char, title: &str, aside: &str, body: impl FnOnce(&mut egui::Ui)) {
    let p = pal();
    egui::Frame::new()
        .fill(p.surface)
        .stroke(egui::Stroke::new(1.0, p.line))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
                glyph(ui, r.center(), icon, 14.0, p.accent);
                ui.add(egui::Label::new(egui::RichText::new(title).font(semibold(13.5)).color(p.ink)).selectable(false));
                if !aside.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(aside).small().color(p.muted)).selectable(false));
                    });
                }
            });
            ui.add_space(4.0);
            body(ui);
        });
}

/// One value of a card: its name small above it.
struct Field<'a> {
    label: &'a str,
    value: String,
    /// Shown faint when there is no value.
    empty: &'static str,
    /// The tooltip, where the value shown is a shortened one.
    hover: Option<String>,
}

impl<'a> Field<'a> {
    fn new(label: &'a str, value: impl Into<String>) -> Self {
        Self { label, value: value.into(), empty: "—", hover: None }
    }
}

/// A card's values, two across where there is room.
fn fields(ui: &mut egui::Ui, items: &[Field<'_>]) {
    let across = if ui.available_width() >= 300.0 { 2 } else { 1 };
    let p = pal();
    for row in items.chunks(across) {
        ui.columns(across, |cols| {
            for (ui, f) in cols.iter_mut().zip(row) {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add(egui::Label::new(egui::RichText::new(f.label).small().color(p.muted)).truncate());
                if f.value.is_empty() {
                    ui.add(egui::Label::new(egui::RichText::new(f.empty).color(p.muted.gamma_multiply(0.55))).selectable(false));
                } else {
                    ui.add(egui::Label::new(egui::RichText::new(&f.value).color(p.ink)).truncate())
                        .on_hover_text(f.hover.as_deref().unwrap_or(&f.value));
                }
            }
        });
        ui.add_space(3.0);
    }
}

/// One figure of the strip under the buttons: versions, size, last change.
fn stat(ui: &mut egui::Ui, icon: char, label: &str, value: &str, hover: &str) {
    let p = pal();
    ui.spacing_mut().item_spacing.y = 1.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        let (r, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
        glyph(ui, r.center(), icon, 11.0, p.muted);
        ui.add(egui::Label::new(egui::RichText::new(label).small().color(p.muted)).selectable(false));
    });
    let r = ui.add(egui::Label::new(egui::RichText::new(value).font(semibold(14.0)).color(p.ink)).truncate());
    if !hover.is_empty() {
        r.on_hover_text(hover);
    }
}

#[cfg(test)]
mod tests;
