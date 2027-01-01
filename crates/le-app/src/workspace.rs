//! The native Workspace owns the application pages. Its list of editors is a
//! snapshot, never a second owner of an image, project lock or undo history.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::chrome::{Cmd, icon, semibold};
use crate::theme::pal;
use crate::windows::Ask;
use crate::{EditorWindow, KeyAction, Screen, keymap, kit};
use eframe::egui::{self, RichText, Ui, vec2};
use le_ui::ribbon;

#[cfg(test)]
mod tests;
mod welcome;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Page {
    #[default]
    Projects,
    OpenProjects,
    Plugins,
    Settings,
    Help,
}

pub(crate) const SYNC_LABEL: &str = "Sync scrolling";
pub(crate) const SYNC_TIP: &str = "Share cursor movement, scrolling and selection highlights across checked hex windows. A row filter pauses sync in that window. Each window adds its own offset. Compare has a separate offset and Connect takes priority for that pair.";

const PAGES: [(Page, &str); 5] = [
    (Page::Projects, "Projects"),
    (Page::OpenProjects, "Open projects"),
    (Page::Plugins, "Plugins"),
    (Page::Settings, "Settings"),
    (Page::Help, "Help"),
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OpenEditor {
    pub(crate) id: u64,
    pub(crate) colour: crate::chrome::WindowColour,
    pub(crate) root: PathBuf,
    pub(crate) project: String,
    pub(crate) version_id: String,
    pub(crate) version: String,
    pub(crate) dirty: bool,
    pub(crate) writable: bool,
    pub(crate) sync: bool,
    pub(crate) row_filter_active: bool,
    pub(crate) sync_offset: i64,
    pub(crate) offset: usize,
}

/// A binary opened from the command line without a project or version tree.
pub(crate) struct OpenFile {
    pub(crate) id: u64,
    pub(crate) colour: crate::chrome::WindowColour,
    pub(crate) source: String,
    pub(crate) dirty: bool,
}

#[derive(Default)]
pub(crate) struct Workspace {
    pub(crate) enabled: bool,
    pub(crate) page: Page,
    welcome: Option<welcome::Welcome>,
    pub(crate) editors: Vec<OpenEditor>,
    /// The editor a search result is compared with or imported into when no reference is chosen.
    pub(crate) pair_target: Option<u64>,
    pub(crate) open_list: Option<crate::browser::Browser>,
    pub(crate) manage_windows: bool,
    pub(crate) files: Vec<OpenFile>,
    /// Saved versions in tree order, including those without an editor.
    pub(crate) trees: HashMap<PathBuf, Vec<WorkspaceVersion>>,
    /// Ordered by selection, so the first editor becomes side A.
    pub(crate) pair: Vec<u64>,
    pub(crate) last_page: Option<Page>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WorkspaceVersion {
    pub(crate) depth: usize,
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) original: bool,
    pub(crate) draft: bool,
}

impl Workspace {
    pub(crate) fn open_welcome(&mut self, ctx: &egui::Context) {
        self.welcome = Some(welcome::Welcome::new(ctx));
        ctx.request_repaint();
    }

    pub(crate) fn chrome(&mut self, ui: &mut Ui) {
        let mut notes = Vec::new();
        let count = self.editors.len() + self.files.len();
        if count > 0 {
            let label = if count == 1 { "editor" } else { "editors" };
            notes.push((format!("{count} {label} open"), false));
            let dirty = self.editors.iter().filter(|d| d.dirty).count() + self.files.iter().filter(|f| f.dirty).count();
            if dirty > 0 {
                notes.push((format!("{dirty} modified"), true));
            }
        }
        let bottom = ribbon::chrome(ui, |ui| {
            ribbon::title_bar(ui, "LlandowEditor Workspace", &notes, |_, _, _| {});
            if self.welcome.is_none() {
                ribbon::page_tabs(ui, &mut self.page, &PAGES);
            }
        });
        crate::app::placing::set_chrome_bottom(ui.ctx(), bottom);
    }

    fn windows(&mut self, ui: &mut Ui, asks: &mut Vec<Ask>) {
        self.pair.retain(|id| self.editors.iter().any(|editor| editor.id == *id));
        let syncing = self.editors.iter().any(|d| d.sync);
        header(ui, icon::WINDOWS, "Open projects", |ui| {
            if !self.editors.is_empty() && self.manage_windows && view_switch(ui, true) == Some(false) {
                self.manage_windows = false;
            }
            if kit::command(ui, icon::WINDOWS, "Sessions…", false, true).clicked() {
                asks.push(Ask::Sessions);
            }
            if !self.editors.is_empty() {
                ui.weak(format!("{} of 2 selected", self.pair.len()));
                if kit::command(ui, icon::DIFF, "Compare selected", true, self.pair.len() == 2)
                    .on_hover_text("Compare the two open editors in the order you selected them")
                    .clicked()
                    && let [a, b] = self.pair[..]
                {
                    asks.push(Ask::CompareEditors(a, b));
                }
                if syncing && kit::command(ui, icon::SYNC, "Stop all sync", false, true).clicked() {
                    asks.extend(self.editors.iter().filter(|d| d.sync).map(|d| Ask::SyncEditor(d.id, false)));
                }
            }
        });
        body(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("workspace-editors").auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.;
                if self.editors.is_empty() && self.files.is_empty() {
                    kit::detail_section(ui, Some(icon::NEW_WINDOW), "No hex windows open", |ui| {
                        ui.label("Open a project or choose a version in the project database.");
                        ui.add_space(5.);
                        if kit::command(ui, icon::PROJECT, "Browse projects", true, true).clicked() {
                            self.page = Page::Projects;
                        }
                    });
                    return;
                }
                if !self.files.is_empty() {
                    kit::detail_section(ui, Some(icon::DOCUMENT), "Standalone files", |ui| {
                        for file in &self.files {
                            file.row(ui, asks);
                        }
                    });
                }
                if !self.editors.is_empty() {
                    ui.weak("Select two open versions to compare. Tick Sync scrolling to move through files together.");
                }
                let offset_column = syncing.then(|| OpenEditor::offset_width(ui));
                // Keep projects in opening order, even when their windows were
                // opened alternately. Within a project use the version tree.
                let mut shown = std::collections::HashSet::new();
                for project in &self.editors {
                    if !shown.insert(&project.root) {
                        continue;
                    }
                    let root = &project.root;
                    kit::detail_section(ui, Some(icon::PROJECT), &project.project, |ui| {
                        ui.horizontal(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if kit::command(ui, icon::CLOSE, "Close project", false, true)
                                    .on_hover_text("Review and close all hex windows for this project")
                                    .clicked()
                                {
                                    asks.push(Ask::CloseProject(root.clone()));
                                }
                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    let path = root.display().to_string();
                                    ui.add(egui::Label::new(RichText::new(&path).weak()).truncate()).on_hover_text(&path);
                                });
                            });
                        });
                        let mut open: Vec<_> = self.editors.iter().filter(|d| &d.root == root).collect();
                        for version in self.trees.get(root).into_iter().flatten() {
                            let editor = open.iter().position(|d| d.version_id == version.id).map(|i| open.remove(i));
                            version.row(ui, root, editor, offset_column, &mut self.pair, asks);
                        }
                        // A missing or stale tree must never hide a live window.
                        for editor in open {
                            let version =
                                WorkspaceVersion { id: editor.version_id.clone(), name: editor.version.clone(), ..Default::default() };
                            version.row(ui, root, Some(editor), offset_column, &mut self.pair, asks);
                        }
                    });
                }
            });
        });
    }
}

/// The same switch on both lists of the Open projects page. Returns the
/// list asked for: `true` for the windows.
pub(crate) fn view_switch(ui: &mut Ui, windows: bool) -> Option<bool> {
    let items = [
        kit::TabItem {
            tip: Some("Open projects with their details, versions and files"),
            ..kit::TabItem::new(false, "By project").icon(icon::PROJECT)
        },
        kit::TabItem {
            tip: Some("Every hex window: show, compare, sync or close individual editors and standalone files"),
            ..kit::TabItem::new(true, "By window").icon(icon::WINDOWS)
        },
    ];
    kit::tabs(ui, windows, &items).filter(|picked| *picked != windows)
}

impl WorkspaceVersion {
    fn row(
        &self,
        ui: &mut Ui,
        root: &Path,
        editor: Option<&OpenEditor>,
        offset_column: Option<f32>,
        pair: &mut Vec<u64>,
        asks: &mut Vec<Ask>,
    ) {
        ui.separator();
        ui.push_id((root, &self.id), |ui| {
            let line = ui.text_style_height(&egui::TextStyle::Body);
            let compact = ui.available_width() < line * 48.;
            // Allow for the buttons and checkboxes, then keep enough space for name and status.
            let buttons = line * 15. + 150.;
            let inline_offset = offset_column.filter(|width| !compact && ui.available_width() >= line * 21. + buttons + width);
            // The name is the row's main action: show the window, or open one.
            let chosen = std::cell::Cell::new(false);
            let title = |ui: &mut Ui| {
                if self.title(ui, editor) {
                    chosen.set(true);
                }
            };
            let status = |ui: &mut Ui| self.status(ui, editor);
            if compact && let Some(editor) = editor {
                ui.horizontal(title);
                ui.horizontal_wrapped(status);
                editor.actions(ui, pair, asks, compact, None);
                if chosen.get() {
                    asks.push(Ask::ShowEditor(editor.id));
                }
                return;
            }
            ui.horizontal(|ui| {
                if compact {
                    let width = (ui.available_width() - line * 3. - 56.).max(1.);
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        ui.horizontal(title);
                        ui.horizontal_wrapped(status);
                    });
                } else {
                    // Keep the status and window controls aligned across all depths.
                    let controls = inline_offset.map_or(line * 22. + 104., |width| buttons + width);
                    let info = ui.available_width() - controls;
                    let state = (info * 0.52).min(line * 17.);
                    ui.horizontal(|ui| {
                        ui.set_width(info - state);
                        title(ui);
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.set_width(state);
                        status(ui);
                    });
                }
                if let Some(editor) = editor {
                    ui.vertical(|ui| editor.actions(ui, pair, asks, compact, inline_offset));
                } else {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let tip = if self.draft { "Resume this version’s draft in a new hex window" } else { "Open in a new hex window" };
                        if kit::command(ui, icon::NEW_WINDOW, "Open", false, true).on_hover_text(tip).clicked() {
                            asks.push(Ask::OpenVersion(root.to_owned(), self.id.clone()));
                        }
                    });
                }
            });
            if chosen.get() {
                asks.push(match editor {
                    Some(editor) => Ask::ShowEditor(editor.id),
                    None => Ask::OpenVersion(root.to_owned(), self.id.clone()),
                });
            }
        });
    }

    fn title(&self, ui: &mut Ui, editor: Option<&OpenEditor>) -> bool {
        let p = pal();
        let indent = (self.depth as f32 * 16.).min((ui.available_width() - 100.).max(0.));
        let (branch, _) = ui.allocate_exact_size(vec2(indent + 14., 18.), egui::Sense::hover());
        let dot = branch.right_center() - vec2(7., 0.);
        if indent > 0. {
            let bend = dot.x - indent.min(16.);
            let stroke = egui::Stroke::new(1., p.border);
            ui.painter().vline(bend, branch.top()..=dot.y, stroke);
            ui.painter().hline(bend..=dot.x - 6., dot.y, stroke);
        }
        let ink = editor.map_or(p.muted, |e| e.colour.accent());
        if self.original {
            ui.painter().circle_filled(dot, 4., ink);
        } else {
            ui.painter().circle_stroke(dot, 3.5, egui::Stroke::new(1.5, ink));
        }
        let text = RichText::new(&self.name);
        let action = if editor.is_some() { "Click to bring its hex window to the front" } else { "Click to open in a new hex window" };
        ui.add(
            egui::Label::new(if editor.is_some() { text.strong() } else { text }).truncate().selectable(false).sense(egui::Sense::click()),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("{}  ·  {}\n{action}", self.name, self.id))
        .clicked()
    }

    fn status(&self, ui: &mut Ui, editor: Option<&OpenEditor>) {
        let p = pal();
        let line = ui.text_style_height(&egui::TextStyle::Body);
        let (label, ink) = match editor {
            Some(e) if e.dirty => ("Open · modified", p.warning()),
            Some(_) => ("Open", p.accent),
            None => ("Closed", p.muted),
        };
        // Reserve space for the longest state so offsets share a column.
        ui.horizontal(|ui| {
            if ui.available_width() >= line * 13. {
                ui.set_min_width(line * 6.5);
            }
            ui.colored_label(ink, label);
        });
        if let Some(editor) = editor {
            ui.add(egui::Label::new(RichText::new(format!("0x{:08X}", editor.offset)).monospace()).extend());
            if !editor.writable {
                ui.weak("Read-only");
            }
        } else if self.draft {
            kit::chip(ui, icon::EDIT, "Draft available", p.warning());
        }
        if self.original && self.name != "Original" {
            kit::chip(ui, icon::VERSIONS, "Original", p.muted);
        }
    }
}

fn window_buttons(ui: &mut Ui, id: u64, asks: &mut Vec<Ask>, compact: bool) {
    let close = if compact {
        kit::icon_button(ui, icon::CLOSE, "Close editor", true, true)
    } else {
        kit::command(ui, icon::CLOSE, "Close editor", false, true)
    };
    if close.on_hover_text("Close this hex window").clicked() {
        asks.push(Ask::CloseEditor(id));
    }
    if kit::command(ui, icon::NEW_WINDOW, "Show", false, true).on_hover_text("Bring this hex window to the front").clicked() {
        asks.push(Ask::ShowEditor(id));
    }
}

impl OpenFile {
    fn name(source: &str) -> &str {
        Path::new(source).file_name().and_then(|s| s.to_str()).unwrap_or(source)
    }

    fn row(&self, ui: &mut Ui, asks: &mut Vec<Ask>) {
        ui.push_id(self.id, |ui| {
            ui.separator();
            let title = |ui: &mut Ui| {
                let (mark, _) = ui.allocate_exact_size(vec2(14., 18.), egui::Sense::hover());
                ui.painter().circle_filled(mark.center(), 4., self.colour.accent());
                ui.add(egui::Label::new(RichText::new(Self::name(&self.source)).strong()).truncate()).on_hover_text(&self.source);
            };
            let line = ui.text_style_height(&egui::TextStyle::Body);
            let compact = ui.available_width() < line * 34.;
            let actions = |ui: &mut Ui| {
                window_buttons(ui, self.id, asks, compact);
                if self.dirty {
                    ui.colored_label(pal().warning(), "Modified in memory");
                } else {
                    ui.colored_label(pal().accent, "Open");
                }
            };
            let layout = egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true);
            if compact {
                ui.horizontal(title);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.), layout, actions);
            } else {
                ui.horizontal(|ui| {
                    let width = ui.available_width() - line * 22.;
                    ui.horizontal(|ui| {
                        ui.set_width(width);
                        title(ui);
                    });
                    ui.with_layout(layout, actions);
                });
            }
        });
    }
}

impl OpenEditor {
    fn offset_box_width() -> f32 {
        // Fixed margins and arrows plus space for a signed eight-digit hex address.
        22. + 79. * ribbon::scale()
    }

    fn offset_width(ui: &Ui) -> f32 {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let label = ui.painter().layout_no_wrap("Offset".into(), font, pal().ink).size().x;
        label + Self::offset_box_width() + 3. * ui.spacing().item_spacing.x
    }

    fn offset_field(&self, ui: &mut Ui, asks: &mut Vec<Ask>) {
        ui.weak("Offset");
        ui.spacing_mut().interact_size.x = Self::offset_box_width().min(ui.available_width());
        if let Some(offset) = kit::sync_offset_field(ui, self.sync_offset) {
            asks.push(Ask::SyncOffset(self.id, offset));
        }
    }

    fn actions(&self, ui: &mut Ui, pair: &mut Vec<u64>, asks: &mut Vec<Ask>, compact: bool, inline_offset: Option<f32>) {
        // Keep Show, Close and Sync aligned even as Compare becomes
        // Side A or Side B. The version name keeps the remaining width.
        let layout = egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true);
        let size = vec2(ui.available_width(), (ui.text_style_height(&egui::TextStyle::Button) + 8.).max(28.));
        let check = ui
            .allocate_ui_with_layout(size, layout, |ui| {
                window_buttons(ui, self.id, asks, compact);
                if let Some(width) = inline_offset {
                    ui.allocate_ui_with_layout(vec2(width, size.y), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        // Reserve this space on unsynced rows so the checkboxes stay aligned.
                        ui.set_width(width);
                        if self.sync {
                            ui.add_space(ui.spacing().item_spacing.x);
                            ui.spacing_mut().interact_size.y = size.y;
                            self.offset_field(ui, asks);
                        }
                    });
                }
                let mut sync = self.sync;
                let label = if sync && self.row_filter_active {
                    RichText::new("Sync scrolling\nPaused by row filter").size(11. * ribbon::scale()).color(pal().warning())
                } else {
                    RichText::new(SYNC_LABEL)
                };
                let check = ui.checkbox(&mut sync, label).on_hover_text(SYNC_TIP);
                if check.changed() {
                    asks.push(Ask::SyncEditor(self.id, sync));
                }
                let side = pair.iter().position(|id| *id == self.id);
                let mut selected = side.is_some();
                let label = match side {
                    Some(0) => "Side A",
                    Some(_) => "Side B",
                    None => "Compare",
                };
                if ui
                    .add_enabled(selected || pair.len() < 2, egui::Checkbox::new(&mut selected, label))
                    .on_hover_text("Select two open versions, even from different projects")
                    .changed()
                {
                    if selected {
                        pair.push(self.id);
                    } else {
                        pair.retain(|id| *id != self.id);
                    }
                }
                check.rect
            })
            .inner;
        if self.sync && inline_offset.is_none() {
            ui.horizontal(|ui| {
                // Follow the checkbox even when the row wraps at a narrow width.
                let room = (ui.available_width() - Self::offset_width(ui)).max(0.);
                ui.add_space((check.left() - ui.next_widget_position().x).clamp(0., room));
                self.offset_field(ui, asks);
            });
        }
    }
}

impl EditorWindow {
    /// Keep the native window title and the painted title in step.
    pub(crate) fn standalone_title(&self) -> Option<String> {
        if !self.session.managed || self.source.is_empty() || self.session.document.is_some() || self.project.is_some() {
            return None;
        }
        let name = OpenFile::name(&self.source);
        Some(if self.grid.image.changed_bytes() != 0 { format!("{name} *") } else { name.to_owned() })
    }

    pub(crate) fn show_workspace(&mut self, ui: &mut Ui) {
        if let Some(welcome) = &self.workspace.welcome {
            if let Some(leave) = welcome.show(ui, &mut self.settings) {
                if leave == welcome::Leave::Sample {
                    self.choose(crate::app::start::Choice::Sample);
                }
                // With no projects folder chosen, the sample was called off.
                if leave == welcome::Leave::Continue || self.settings.projects_root.is_some() {
                    self.workspace.welcome = None;
                }
                ui.ctx().request_repaint();
            }
            return;
        }
        // The new project wizard can request sign-in above itself. Otherwise
        // the same request (including at startup) opens the embedded page.
        if self.tools.new_project.is_some() && self.plugins.open {
            self.plugins.show_management(ui.ctx(), self.application.account_mut().as_deref_mut());
        } else if std::mem::take(&mut self.plugins.open) {
            self.workspace.page = Page::Plugins;
        }
        let keys = keymap::get(ui.ctx());
        if std::mem::take(&mut self.shell.prefs.open)
            || (self.workspace.page != Page::Settings && keys.pressed(ui.ctx(), KeyAction::Preferences))
        {
            self.workspace.page = Page::Settings;
        }
        let page = self.workspace.page;
        let previous = self.workspace.last_page.replace(page);
        if previous != Some(page) {
            // Startup prompts and keyboard commands can switch the page
            // after this frame's tab strip has already been painted.
            ui.ctx().request_repaint();
            match previous {
                Some(Page::Plugins) => self.plugins.leave_page(),
                Some(Page::Settings) if self.shell.prefs.leave_page() => self.settings.save(),
                _ => {}
            }
        }
        if page != Page::Projects
            && let Some(problem) = &self.project_problem
        {
            let mut dismiss = false;
            egui::Panel::top("workspace-problem").resizable(false).show(ui, |ui| {
                ui.horizontal(|ui| {
                    dismiss = kit::icon_button(ui, icon::CLOSE, "Dismiss message", true, false).clicked();
                    ui.add(egui::Label::new(RichText::new(problem).color(pal().warning())).wrap());
                });
            });
            if dismiss {
                self.project_problem = None;
            }
        }
        match page {
            Page::Projects => {
                if self.screen == Screen::Start || self.browser.is_none() {
                    self.open_browser();
                }
                if let Some(problem) = self.project_problem.take() {
                    self.report_problem(problem);
                }
                self.show_browser(ui);
            }
            Page::OpenProjects => {
                if self.workspace.editors.is_empty() {
                    self.workspace.manage_windows = false;
                }
                if self.workspace.manage_windows || self.workspace.editors.is_empty() || self.workspace.open_list.is_none() {
                    self.workspace.windows(ui, &mut self.asks);
                } else {
                    self.show_open_browser(ui);
                }
            }
            Page::Plugins => {
                self.plugins.show_page(ui, self.application.account_mut().as_deref_mut());
            }
            Page::Settings => {
                header(ui, icon::SETTINGS, "Program settings", |ui| {
                    ui.weak("Changes are saved automatically.");
                });
                body(ui, |ui| {
                    let prefs = self.shell.prefs.show_page(ui, &mut self.settings);
                    self.apply_preferences(prefs);
                });
            }
            Page::Help => self.workspace_help(ui),
        }
        self.help_dialogs(ui, &keys);
    }

    fn workspace_help(&mut self, ui: &mut Ui) {
        use crate::about_ui::Page as About;
        use le_services::feedback::Kind;
        header(ui, icon::INFO, "Help", |ui| {
            if kit::command(ui, icon::INFO, "Help pages", false, true).clicked() {
                self.run(ui.ctx(), Cmd::Help);
            }
            if kit::command(ui, icon::APP, "Welcome screen", false, true).clicked() {
                self.workspace.open_welcome(ui.ctx());
            }
            if kit::command(ui, icon::NEW_PROJECT, "Sample project", false, true).on_hover_text(crate::project::sample::HINT).clicked() {
                self.choose(crate::app::start::Choice::Sample);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if kit::command(ui, icon::EXIT, "Exit LlandowEditor", false, true).clicked() {
                    self.asks.push(Ask::Exit);
                }
            });
        });
        body(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("workspace-help").show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.;
                kit::detail_section(ui, Some(icon::VERSIONS), "Working with versions", |ui| {
                    ui.label("Choose a version in Projects to open its hex window. Choosing an open version brings that window to the front.");
                    ui.label("Versions in the same project share their maps. Save a new version to keep a separate copy of your edits.");
                    ui.label("Open projects lists the projects in your editor windows. Select a project to see its versions. Switch to By window to compare, sync or close individual windows.");
                    ui.label("To compare two open versions, tick Compare in each row and choose Compare selected.");
                    ui.label("Close editor affects one window. Close project reviews all its windows. Save changes as a new version, overwrite an eligible version or discard the edits.");
                });
                kit::detail_section(ui, Some(icon::SYNC), SYNC_LABEL, |ui| {
                    ui.label("Tick Sync scrolling to share movement, scrolling and selection highlights across hex windows, even across projects.");
                    ui.label("Leave Offset at zero for matching addresses. Enter a signed hexadecimal offset to shift one window. For example, +0x100 shows 0x1100 when the other window is at 0x1000.");
                    ui.label("Press Enter to apply an offset or Esc to cancel. Clear a row filter to resume sync.");
                    ui.label("Compare has its own alignment. Choose Use sync offset to copy the difference between two synced windows. Connect takes priority for those two windows.");
                });
                for (title, mark, actions) in [
                    ("LlandowEditor", icon::APP, [
                        (icon::KEYBOARD, "Keyboard shortcuts", Cmd::Shortcuts),
                        (icon::INFO, "About", Cmd::About(About::About)),
                        (icon::DOCUMENT, "Licence", Cmd::About(About::Licence)),
                        (icon::INFO, "What's new", Cmd::WhatsNew),
                        (icon::INFO, crate::outgoing_ui::TITLE, Cmd::Outgoing),
                    ].to_vec()),
                    ("Feedback", icon::NOTE, [
                        (icon::WARNING, "Report a bug", Cmd::Feedback(Kind::Bug)),
                        (icon::NOTE, "Report a problem", Cmd::Feedback(Kind::Problem)),
                        (icon::ADD, "Suggest a feature", Cmd::Feedback(Kind::Feature)),
                    ].to_vec()),
                ] {
                    kit::detail_section(ui, Some(mark), title, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (glyph, label, cmd) in actions {
                                if kit::command(ui, glyph, label, false, true).clicked() {
                                    self.run(ui.ctx(), cmd);
                                }
                            }
                        });
                    });
                }
            });
        });
    }
}

fn header(ui: &mut Ui, mark: char, title: &str, actions: impl FnOnce(&mut Ui)) {
    let p = pal();
    let frame = egui::Frame::new().fill(p.surface).inner_margin(egui::Margin::symmetric(12, 9));
    egui::Panel::top("workspace-header").resizable(false).frame(frame).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let (tile, _) = ui.allocate_exact_size(vec2(30., 30.), egui::Sense::hover());
            ui.painter().rect_filled(tile, 6., p.accent);
            kit::glyph(ui, tile.center(), mark, 16., p.on_accent);
            ui.label(RichText::new(title).font(semibold(18.)));
            ui.add_space(8.);
            actions(ui);
        });
    });
}

fn body(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    egui::CentralPanel::default().frame(egui::Frame::new().fill(pal().face).inner_margin(12)).show(ui, contents);
}
