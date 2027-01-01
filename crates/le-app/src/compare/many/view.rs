//! The "Compare several" window: choosing the sides, the table, one map
//! opened, and the way from here to the ordinary Compare.

use std::path::Path;
use std::sync::atomic::Ordering;

use eframe::egui::{self, Align2, Color32, Pos2, Rect, RichText, Sense, Vec2};
use egui_extras::{Column as Width, TableBuilder};
use le_core::compare::Direction;
use le_core::project::Project;
use le_ui::dialog;

use super::{CompareMany, Effect, Line, MOST_SIDES, SideRef, SortBy, Value, cell_text, cell_tip, pick_memory, refusal};
use crate::EditorWindow;
use crate::grid::HexGrid;

/// The size of a value of the opened map.
const CELL: Vec2 = Vec2::new(120.0, 20.0);

impl EditorWindow {
    pub(crate) fn open_compare_many(&mut self) {
        let Some(project) = &self.project else { return };
        let root = self.settings.projects_root.clone();
        let file = root.as_deref().and_then(crate::app::settings::index_file);
        self.compare_many.open(project, root, file);
    }

    pub(crate) fn compare_many_dialog(&mut self, ctx: &egui::Context) {
        if !self.compare_many.open {
            return;
        }
        let Some(project) = &self.project else {
            self.compare_many = CompareMany::default();
            return;
        };
        let colours = self.settings.colours.over(crate::theme::Colours::for_theme(self.settings.theme));
        let effect = self.compare_many.show(ctx, project, &self.grid, [colours.higher, colours.lower]);
        if let Some(Effect::Compare(side, memory)) = effect {
            self.compare_with_side(side, &memory);
        }
    }

    /// The ordinary Compare of the working copy against a side of the table.
    pub(crate) fn compare_with_side(&mut self, side: SideRef, memory: &str) {
        if !self.pass_edits_to_project() {
            return;
        }
        let Some(project) = &self.project else { return };
        let loaded = match &side {
            SideRef::Working => return,
            SideRef::Version(id) => crate::compare::side::CompareSide::this_version(project, id),
            SideRef::Other { root, version } => crate::compare::side::CompareSide::other_memory(root, version, Some(memory)),
        };
        match loaded {
            Ok(loaded) => {
                let len = self.grid.image.len();
                if let Some(crate::compare::side::Effect::Open) = self.compare.set_side_b(loaded, len) {
                    self.open_workspace();
                }
            }
            Err(e) => self.compare_many.note = Some(format!("Could not load that version: {e}")),
        }
    }
}

impl CompareMany {
    /// Draw the windows. `colours` are those for a higher and a lower value.
    pub(crate) fn show(&mut self, ctx: &egui::Context, project: &Project, grid: &HexGrid, colours: [Color32; 2]) -> Option<Effect> {
        if !self.open {
            return None;
        }
        if self.owner.as_deref() != Some(project.root()) {
            *self = CompareMany::default();
            return None;
        }
        self.poll(project, grid, ctx);
        let mut effect = None;
        let mut open = true;
        dialog::window(ctx, "Compare several").id(egui::Id::unique("compare-several")).open(&mut open).default_size([1000.0, 620.0]).show(
            ctx,
            |ui| {
                if self.choosing {
                    self.choose(ui, project, grid);
                } else {
                    effect = self.result(ui);
                }
                if let Some(note) = &self.note {
                    ui.colored_label(ui.visuals().warn_fg_color, note);
                }
            },
        );
        self.open = open;
        if open {
            self.opened_map(ctx, colours);
        }
        effect
    }

    fn choose(&mut self, ui: &mut egui::Ui, project: &Project, grid: &HexGrid) {
        ui.label("Choose two to eight sides. The maps of the first are the rows, and every other side is measured against it.");
        let mut first = None;
        let mut remove = None;
        for (i, chosen) in self.chosen.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(format!("{}.", i + 1));
                ui.add(egui::Label::new(RichText::new(&chosen.title).strong()).truncate());
                if i == 0 {
                    ui.weak("first");
                } else if ui.small_button("Make first").clicked() {
                    first = Some(i);
                }
                if ui.small_button("Remove").clicked() {
                    remove = Some(chosen.side.clone());
                }
            });
        }
        if let Some(at) = first {
            self.make_first(at);
        }
        if let Some(side) = remove {
            self.toggle(side, "");
        }
        ui.separator();
        egui::ScrollArea::vertical().id_salt("compare-several-sides").max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
            dialog::heading(ui, "This project");
            self.tick(ui, SideRef::Working, "Working copy", "Working copy");
            for v in project.versions().versions.iter().rev() {
                self.tick(ui, SideRef::Version(v.version_id.clone()), &v.name, &v.name);
            }
            egui::CollapsingHeader::new("Other projects").id_salt("compare-several-others").show(ui, |ui| self.other_sides(ui, project));
        });
        dialog::actions(ui, |ui| {
            let ready = refusal(self.chosen.len()).is_none();
            if ui.add(egui::Button::new("Compare").selected(ready)).clicked() {
                let ctx = ui.ctx().clone();
                self.start(project, grid, &ctx);
            }
        });
    }

    fn tick(&mut self, ui: &mut egui::Ui, side: SideRef, label: &str, title: &str) {
        let mut on = self.chosen.iter().any(|c| c.side == side);
        let room = on || self.chosen.len() < MOST_SIDES;
        let response = ui.add_enabled(room, egui::Checkbox::new(&mut on, label)).on_disabled_hover_text("Up to eight sides.");
        if response.changed() {
            self.toggle(side, title);
        }
    }

    /// Saved versions of the other projects that hold the memory on screen.
    fn other_sides(&mut self, ui: &mut egui::Ui, project: &Project) {
        self.others.poll(ui.ctx());
        if let Some(problem) = &self.others.problem {
            ui.colored_label(ui.visuals().warn_fg_color, problem);
        }
        let (Some(root), Some(index)) = (self.others.root.clone(), self.others.index.clone()) else {
            ui.weak("No projects folder has been chosen.");
            return;
        };
        let element = project.active_element();
        let mut any = false;
        for entry in &index.entries {
            let Some(summary) = &entry.summary else { continue };
            let path: std::path::PathBuf = index.path_of(&root, entry);
            let memories = summary.elements.iter().map(|e| (e.element_id.as_str(), e.name.as_str()));
            if same_folder(&path, project.root()) || pick_memory(memories, &element.element_id, &element.name).is_none() {
                continue;
            }
            any = true;
            egui::CollapsingHeader::new(entry.name()).id_salt(("compare-several-project", &entry.rel_path)).show(ui, |ui| {
                for v in &summary.versions {
                    let side = SideRef::Other { root: path.clone(), version: v.version_id.clone() };
                    self.tick(ui, side, &v.name, &format!("{} · {}", summary.name, v.name));
                }
            });
        }
        if !any {
            ui.weak(if self.others.refresh.is_some() { "Looking for projects…" } else { "No other projects with this memory." });
        }
    }

    fn result(&mut self, ui: &mut egui::Ui) -> Option<Effect> {
        if let Some(job) = &self.job {
            ui.horizontal(|ui| {
                ui.spinner();
                let done = job.progress.load(Ordering::Relaxed);
                match job.total {
                    0 => ui.label("Comparing maps…"),
                    total => ui.label(format!("Comparing maps… {done} of {total}")),
                };
            });
            if self.report.is_none() {
                if ui.button("Cancel").clicked() {
                    self.cancel();
                }
                return None;
            }
        }
        let report = self.report.clone()?;
        let mut effect = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button("Change sides").clicked() {
                self.choosing = true;
            }
            ui.checkbox(&mut self.differing_only, "Only maps that differ somewhere")
                .on_hover_text("Hide the maps that are the same on every side");
            let label = ui.label("Search name or ID");
            ui.add(egui::TextEdit::singleline(&mut self.search).desired_width(180.0)).labelled_by(label.id);
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Open Compare: working copy with");
            for (chosen, side) in self.compared.iter().zip(&report.sides).filter(|(c, _)| c.side != SideRef::Working) {
                if ui.button(&chosen.title).on_hover_text("The ordinary Compare of this pair").clicked() {
                    effect = Some(Effect::Compare(chosen.side.clone(), side.element.clone()));
                }
            }
        });
        ui.separator();
        let shown = self.shown();
        ui.weak(format!("{} of {} maps. Double-click a map to see its values.", shown.len(), report.rows.len()));
        if report.rows.is_empty() {
            ui.weak("The first side has no maps in its enabled packs for this memory.");
            return effect;
        }
        if shown.is_empty() {
            ui.weak("No maps fit this filter.");
            return effect;
        }
        let row_h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        let mut sort = None;
        let mut open = None;
        egui::ScrollArea::horizontal().id_salt("compare-several-table").auto_shrink([false, false]).show(ui, |ui| {
            let mut table = TableBuilder::new(ui)
                .striped(true)
                .resizable(true)
                .sense(Sense::click())
                .auto_shrink([false, false])
                .column(Width::initial(240.0).at_least(80.0).clip(true))
                .column(Width::initial(100.0).at_least(40.0).clip(true));
            for _ in &report.sides {
                table = table.column(Width::initial(170.0).at_least(60.0).clip(true));
            }
            let mut heading = |ui: &mut egui::Ui, text: &str, by: SortBy| {
                ui.horizontal(|ui| {
                    if self.sort == by {
                        sort_arrow(ui, self.descending);
                    }
                    let button = egui::Button::new(RichText::new(text).strong()).frame(false).truncate();
                    if ui.add(button).on_hover_text(text).clicked() {
                        sort = Some(by);
                    }
                });
            };
            table
                .header(row_h + 2.0, |mut header| {
                    header.col(|ui| heading(ui, "Map", SortBy::Name));
                    header.col(|ui| heading(ui, "ID", SortBy::Id));
                    for (i, side) in report.sides.iter().enumerate() {
                        header.col(|ui| heading(ui, &side.title, SortBy::Side(i)));
                    }
                })
                .body(|body| {
                    body.rows(row_h, shown.len(), |mut row| {
                        let at = shown[row.index()];
                        let map = report.map(at);
                        row.col(|ui| {
                            ui.add(egui::Label::new(RichText::new(&map.name).strong()).selectable(false).truncate());
                        });
                        row.col(|ui| {
                            ui.add(egui::Label::new(&map.map_id).selectable(false).truncate()).on_hover_text(&map.map_id);
                        });
                        row.col(|ui| {
                            ui.add(egui::Label::new(format!("{} (first)", map.size_text())).selectable(false).truncate());
                        });
                        for across in &report.rows[at].cells {
                            row.col(|ui| {
                                let text = cell_text(across, &map.unit);
                                let text = match across {
                                    le_core::compare::Across::Same => RichText::new(text).weak(),
                                    _ => RichText::new(text),
                                };
                                let response = ui.add(egui::Label::new(text).selectable(false).truncate());
                                if let Some(tip) = cell_tip(across) {
                                    response.on_hover_text(tip);
                                }
                            });
                        }
                        if row.response().double_clicked() {
                            open = Some(at);
                        }
                    });
                });
        });
        if let Some(by) = sort {
            self.sort_by(by);
        }
        if let Some(row) = open {
            self.open_map(row);
        }
        effect
    }

    fn opened_map(&mut self, ctx: &egui::Context, colours: [Color32; 2]) {
        let Some(detail) = &self.detail else { return };
        let mut open = true;
        dialog::window(ctx, detail.title.clone())
            .id(egui::Id::unique("compare-several-map"))
            .open(&mut open)
            .default_size([820.0, 520.0])
            .show(ctx, |ui| paint_lines(ui, &detail.lines, colours));
        if !open {
            self.detail = None;
        }
    }
}

fn sort_arrow(ui: &mut egui::Ui, descending: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
    let (tip, base) = if descending { (rect.bottom(), rect.top() + 1.0) } else { (rect.top(), rect.bottom() - 1.0) };
    let points = vec![Pos2::new(rect.center().x, tip), Pos2::new(rect.left(), base), Pos2::new(rect.right(), base)];
    ui.painter().add(egui::Shape::convex_polygon(points, ui.visuals().strong_text_color(), egui::Stroke::NONE));
}

/// Folders that are the same project, however they are spelled.
fn same_folder(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Only what is in view is drawn: eight sides of a large map are many values.
fn paint_lines(ui: &mut egui::Ui, lines: &[Line], colours: [Color32; 2]) {
    let columns = lines
        .iter()
        .map(|l| match l {
            Line::Side(_) => 0,
            Line::Columns(c) | Line::Row(_, c) => c.len() + 1,
        })
        .max()
        .unwrap_or(0);
    egui::ScrollArea::both().auto_shrink([false, false]).show_viewport(ui, |ui, view| {
        let size = Vec2::new(columns as f32 * CELL.x, lines.len() as f32 * CELL.y).max(view.size());
        ui.set_min_size(size);
        let origin = ui.min_rect().min;
        let rows = (view.min.y / CELL.y).floor().max(0.0) as usize..((view.max.y / CELL.y).ceil() as usize).min(lines.len());
        let first_column = (view.min.x / CELL.x).floor().max(0.0) as usize;
        let end_column = (view.max.x / CELL.x).ceil() as usize + 1;
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let strong = egui::TextStyle::Body.resolve(ui.style());
        let ink = ui.visuals().text_color();
        let head = ui.visuals().strong_text_color();
        for r in rows {
            let y = origin.y + r as f32 * CELL.y;
            let cell = |c: usize| Rect::from_min_size(Pos2::new(origin.x + c as f32 * CELL.x, y), CELL);
            let draw = |c: usize, value: &Value, heading: bool| {
                if c < first_column || c >= end_column {
                    return;
                }
                let rect = cell(c);
                let fill = match value.direction {
                    Direction::Higher => Some(colours[0]),
                    Direction::Lower => Some(colours[1]),
                    Direction::Same => None,
                };
                if let Some(fill) = fill {
                    ui.painter().rect_filled(rect.shrink(1.0), 2.0, fill.gamma_multiply(0.35));
                }
                let at = rect.right_center() - Vec2::new(4.0, 0.0);
                ui.painter().text(at, Align2::RIGHT_CENTER, &value.text, font.clone(), if heading { head } else { ink });
            };
            match &lines[r] {
                // Stays at the left edge when the values are scrolled sideways.
                Line::Side(title) => {
                    let at = Pos2::new(origin.x + view.min.x + 2.0, y + CELL.y / 2.0);
                    ui.painter().text(at, Align2::LEFT_CENTER, title, strong.clone(), head);
                }
                Line::Columns(values) => values.iter().enumerate().for_each(|(c, v)| draw(c + 1, v, true)),
                Line::Row(y_value, values) => {
                    draw(0, y_value, true);
                    values.iter().enumerate().for_each(|(c, v)| draw(c + 1, v, false));
                }
            }
        }
    });
}
