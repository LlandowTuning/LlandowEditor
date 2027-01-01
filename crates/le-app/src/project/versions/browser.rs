//! Project-wide actions and the searchable, sortable version tree.
use super::*;
use egui::{Align, Frame, Label, Layout, Margin, RichText, Sense, Stroke, vec2};
use egui_extras::{Column, TableBuilder};

impl VersionsUi {
    pub(super) fn header(&mut self, ui: &mut egui::Ui, project: &Project, history: &History) {
        let p = pal();
        let writable = project.is_writable();
        let dirty = writable && project.has_working_changes();
        let versions = &project.versions().versions;
        Frame::new().inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let (tile, _) = ui.allocate_exact_size(vec2(30., 30.), Sense::hover());
                ui.painter().rect_filled(tile, 6., p.accent);
                glyph(ui, tile.center(), icon::VERSIONS, 17., p.on_accent);
                ui.label(RichText::new("Versions").font(semibold(18.)).color(p.ink));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, icon::CLOSE, "Close versions", true, true).on_hover_text("Close versions").clicked() {
                        self.open = false;
                    }
                    crate::kit::divider(ui);
                    if command(ui, icon::IMPORT, "Import file…", false, writable)
                        .on_hover_text("Import a file as a version and compare it with the working copy")
                        .clicked()
                    {
                        self.pick_import = true;
                    }
                    if command(ui, icon::SAVE, "Save version…", true, writable)
                        .on_hover_text("Save the working copy as a new version")
                        .clicked()
                    {
                        self.start_save(Some(project));
                    }
                    // The commands size to the chosen font. Give the project
                    // name the actual space left between them and the title.
                    if ui.available_width() > 68. {
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            crate::kit::divider(ui);
                            let name = &project.manifest().name;
                            ui.add(Label::new(RichText::new(name).color(p.muted)).truncate())
                                .on_hover_text(project.root().display().to_string());
                        });
                    }
                });
            });
            ui.add_space(5.);
            let mut separate_search = false;
            ui.horizontal_wrapped(|ui| {
                let filters = [
                    TabItem::new(Filter::All, "All").count(versions.len()),
                    TabItem::new(Filter::Imported, "Imported").count(history.imported),
                    TabItem::new(Filter::Notes, "With notes").count(history.notes),
                ];
                if let Some(filter) = tabs(ui, self.filter, &filters) {
                    self.filter = filter;
                }
                ui.add_space(4.);
                // At large text sizes even the tree toggle and status can outgrow
                // the space after the tabs. Move the entire action group together.
                let measure = |label: &str, style: egui::TextStyle| {
                    ui.painter().layout_no_wrap(label.into(), style.resolve(ui.style()), p.ink).size().x
                };
                let status_width = if !writable {
                    measure("Read only", egui::TextStyle::Small) + 32.
                } else if dirty {
                    measure("Discard edits…", egui::TextStyle::Body)
                } else {
                    0.
                };
                let tree_width = measure("As tree", egui::TextStyle::Button) + 2. * ui.spacing().button_padding.x;
                if ui.available_size_before_wrap().x < tree_width + status_width + 2. * ui.spacing().item_spacing.x {
                    ui.end_row();
                    ui.set_row_height(ui.spacing().interact_size.y);
                }
                let wide = ui.available_size_before_wrap().x >= 490.;
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let tree = self.sort == Sort::Tree;
                    if ui.selectable_label(tree, "As tree").on_hover_text("Show versions in their project hierarchy").clicked() {
                        self.sort = Sort::Tree;
                        self.descending = false;
                        self.reveal_selection = true;
                    }
                    if !writable {
                        crate::kit::chip(ui, icon::INFO, "Read only", p.muted);
                    } else if dirty {
                        if ui
                            .link("Discard edits…")
                            .on_hover_text("Discard unsaved edits and restore the working copy from its saved version")
                            .clicked()
                        {
                            self.confirm_discard = true;
                        }
                        if wide {
                            crate::kit::chip(ui, icon::WARNING, "Unsaved edits", p.warning());
                        }
                    }
                    // Only split the toolbar when an inline search field
                    // would run into the actions at large text sizes.
                    if ui.available_width() >= 140. {
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| self.search_box(ui));
                    } else {
                        separate_search = true;
                    }
                });
            });
            if separate_search {
                ui.horizontal(|ui| self.search_box(ui));
            }
        });
        let y = ui.next_widget_position().y;
        ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1., p.line));
    }

    fn search_box(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        // Two 16pt icons, two gaps, the frame margins and stroke.
        let width = (ui.available_width() - 54.).min(315.);
        let id = ui.make_persistent_id("version-search");
        let stroke = if ui.memory(|m| m.has_focus(id)) { Stroke::new(1.5, p.accent) } else { Stroke::new(1., p.border) };
        Frame::new().fill(p.field).stroke(stroke).corner_radius(4.).inner_margin(Margin::symmetric(6, 3)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let (r, label) = ui.allocate_exact_size(vec2(16., 20.), Sense::hover());
            label.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, "Search"));
            glyph(ui, r.center(), icon::FIND, 12., p.muted);
            let font = egui::TextStyle::Body.resolve(ui.style());
            let hint = ["Search name, notes, state or path", "Search versions"]
                .into_iter()
                .find(|s| ui.painter().layout_no_wrap(s.to_string(), font.clone(), p.muted).size().x <= width)
                .unwrap_or("Search");
            let search = ui
                .add(egui::TextEdit::singleline(&mut self.search).id(id).frame(Frame::NONE).desired_width(width).hint_text(hint))
                .labelled_by(label.id);
            let (r, clear) = ui.allocate_exact_size(vec2(16., 20.), if self.search.is_empty() { Sense::hover() } else { Sense::click() });
            if !self.search.is_empty() {
                clear.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear search"));
                glyph(ui, r.center(), icon::CLOSE, 10., if clear.hovered() { p.ink } else { p.muted });
                if clear.on_hover_text("Clear search").clicked() {
                    self.search.clear();
                    search.request_focus();
                }
            }
        });
    }

    pub(super) fn table(&mut self, ui: &mut egui::Ui, project: &mut Project, side: &Side, rows: &[history::Row]) -> Option<Effect> {
        let p = pal();
        let mut effect = None;
        let area = ui.available_rect_before_wrap();
        let body = egui::TextStyle::Body.resolve(ui.style());
        let measure = |text: &str, font: &egui::FontId| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), p.ink).size().x + 4.;
        let full_date = measure("0000-00-00 00:00", &body).max(138.);
        // Keep the tree readable on narrow screens. Full timestamps are
        // always available in the details panel and on hover.
        let show_changed = side.history.has_change_dates && area.width() >= 322. + 2. * measure("0000-00-00", &body).max(85.);
        let compact = area.width() < 322. + if show_changed { 2. * full_date } else { full_date };
        let two_lines = compact && area.width() < 190. + full_date;
        let date_font = if two_lines { egui::TextStyle::Small.resolve(ui.style()) } else { body.clone() };
        let date_width = if compact { measure("0000-00-00", &date_font).max(85.) } else { full_date };
        let header_height = ui.spacing().interact_size.y.max(30.);
        let mut sort = None;
        let line = ui.text_style_height(&egui::TextStyle::Body);
        let row_height = if two_lines { 2. * line + 8. } else { (line + 17.).max(34.) };
        let mut table = TableBuilder::new(ui)
            .id_salt(("version-grid", compact, two_lines, show_changed))
            .striped(true)
            .sense(Sense::click())
            .auto_shrink([false, false])
            .column(Column::remainder().at_least(90.).clip(true))
            .column(Column::exact(date_width));
        if show_changed {
            table = table.column(Column::exact(date_width));
        }
        table = table.column(Column::exact(if compact { 72. } else { 104. }));
        if std::mem::take(&mut self.reveal_selection)
            && let Some(i) = rows.iter().position(|r| self.selected.as_ref() == Some(&project.versions().versions[r.index].version_id))
        {
            table = table.scroll_to_row(i, None);
        }
        table
            .header(header_height, |mut header| {
                let columns = [(Sort::Name, "Version"), (Sort::Date, "Created"), (Sort::Changed, "Changed"), (Sort::State, "State")];
                for (field, title) in columns {
                    if field == Sort::Changed && !show_changed {
                        continue;
                    }
                    header.col(|ui| {
                        let active = field == self.sort;
                        let arrow = if !active {
                            ""
                        } else if self.descending {
                            " ▼"
                        } else {
                            " ▲"
                        };
                        let text =
                            RichText::new(format!("{title}{arrow}")).font(semibold(13.)).color(if active { p.accent } else { p.ink });
                        if ui
                            .add(egui::Button::new(text).frame(false).truncate())
                            .on_hover_text(format!("Sort by {}", title.to_lowercase()))
                            .clicked()
                        {
                            sort = Some(field);
                        }
                    });
                }
            })
            .body(|table| {
                table.rows(row_height, rows.len(), |mut row| {
                    let item = &rows[row.index()];
                    let depth = item.depth;
                    let v = &project.versions().versions[item.index];
                    let id = &v.version_id;
                    let selected = self.selected.as_ref() == Some(id);
                    let ink = if selected { p.selection_ink() } else { p.ink };
                    let muted = if selected { ink } else { p.muted };
                    let accent = if selected { p.selection_ink() } else { p.accent };
                    let working = project.versions().working_base_version_id == *id;
                    let original = project.versions().original_version_id == *id;
                    let compared = self.comparing.as_ref() == Some(id);
                    row.set_selected(selected);
                    row.col(|ui| {
                        let cell = ui.max_rect();
                        let indent = (depth as f32 * 16.).min((cell.width() - if two_lines { 108. } else { 85. }).max(0.));
                        let mark = cell.left_center() + vec2(16. + indent, 0.);
                        let paint = ui.painter().with_clip_rect(cell.intersect(ui.clip_rect()));
                        if depth > 0 {
                            let bend = mark - vec2(15., 0.);
                            let stroke = Stroke::new(1., muted.gamma_multiply(0.55));
                            paint.vline(bend.x, cell.top()..=bend.y, stroke);
                            paint.hline(bend.x..=mark.x - 7., bend.y, stroke);
                        }
                        if original || working {
                            paint.circle_filled(mark, 4.5, if working || selected { accent } else { p.success() });
                        } else {
                            paint.circle_stroke(mark, 3.5, Stroke::new(1.5, muted));
                        }
                        let mut tags = Vec::new();
                        if working {
                            tags.push(if !project.has_working_changes() {
                                "Working"
                            } else if compact {
                                "Edited"
                            } else {
                                "Working · edited"
                            });
                        } else if let Some(editor) = self.editor(project, id) {
                            tags.push(if editor.dirty { "Open · modified" } else { "Open" });
                        } else if project.other_draft(id) {
                            tags.push("Draft");
                        }
                        if original && v.name != "Original" {
                            tags.push("Original");
                        }
                        if compared {
                            tags.push("Compared");
                        }
                        if let Some(status) = side.parts.get(id) {
                            tags.push(if status.up_to_date() { "From parts" } else { "Out of date" });
                        }
                        let x = mark.x + 13.;
                        let tag = paint.layout_no_wrap(tags.join(" · "), egui::FontId::proportional(11.5), accent);
                        let font = if selected { semibold(body.size) } else { body.clone() };
                        let room = cell.right() - x - tag.size().x - 14.;
                        let end = if !tags.is_empty()
                            && room >= 65.
                            && paint.layout_no_wrap(v.name.clone(), font.clone(), ink).size().x <= room
                        {
                            let pos = cell.right_center() - vec2(tag.size().x + 6., tag.size().y * 0.5);
                            paint.galley(pos, tag, accent);
                            pos.x - 8.
                        } else {
                            cell.right() - 4.
                        };
                        let mut job = egui::text::LayoutJob::simple_singleline(v.name.clone(), font, ink);
                        job.wrap = egui::text::TextWrapping {
                            max_width: (end - x).max(1.),
                            max_rows: if two_lines { 2 } else { 1 },
                            break_anywhere: !two_lines,
                            ..Default::default()
                        };
                        let name = paint.layout_job(job);
                        paint.galley(egui::pos2(x, cell.center().y - name.size().y * 0.5), name, ink);
                    });
                    let dates = [v.created_at.as_str(), v.source_changed_at().unwrap_or("—")];
                    for value in dates.into_iter().take(if show_changed { 2 } else { 1 }) {
                        row.col(|ui| {
                            let at = short_time(value);
                            let text = if compact { at.get(..10).unwrap_or(&at) } else { &at };
                            ui.horizontal_centered(|ui| {
                                let date = RichText::new(text).font(date_font.clone()).color(muted);
                                ui.add(Label::new(date).selectable(false).truncate());
                            });
                        });
                    }
                    row.col(|ui| {
                        ui.horizontal_centered(|ui| {
                            // The column is narrow: a padlock and one word. The full state is in the details.
                            let state = if v.is_locked() {
                                ui.spacing_mut().item_spacing.x = 4.;
                                lock::padlock(ui, ink);
                                "Locked"
                            } else if v.state.trim().is_empty() {
                                "—"
                            } else {
                                v.state.trim()
                            };
                            ui.add(Label::new(state).selectable(false).truncate());
                        });
                    });
                    let response = row.response();
                    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, &v.name));
                    if response.clicked() || response.secondary_clicked() {
                        self.selected = Some(id.clone());
                    }
                    if response.double_clicked() {
                        effect = self.compare(project, id);
                    }
                    let response = response.on_hover_ui(|ui| {
                        ui.strong(&v.name);
                        ui.label(format!("Created {}", full_time(&v.created_at)));
                        if let Some(changed) = v.source_changed_at() {
                            ui.label(format!("Changed {}", full_time(changed)));
                        }
                        for line in [&v.state, &side.extras(id).text(), &v.notes] {
                            if !line.is_empty() {
                                ui.label(line);
                            }
                        }
                        if let Some(source) = project.import_path_for(v) {
                            ui.label(source);
                        }
                        ui.weak("Double-click to compare. Right-click for more actions.");
                    });
                    let id = id.clone();
                    response.context_menu(|ui| {
                        if let Some(action) = self.version_menu(ui, project, side, &id, project.is_writable(), true) {
                            effect = Some(action);
                        }
                    });
                });
            });
        if let Some(field) = sort {
            self.descending = self.sort == field && !self.descending;
            self.sort = field;
            self.reveal_selection = true;
        }
        if rows.is_empty() {
            let mut panel = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink2(vec2(12., 46.))));
            panel.vertical_centered(|ui| {
                ui.strong("No matching versions");
                if ui.button("Clear search and filters").clicked() {
                    self.search.clear();
                    self.filter = Filter::All;
                }
            });
        }
        effect
    }
}
