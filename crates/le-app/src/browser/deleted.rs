//! The Deleted projects window: bring back a project that Delete moved aside,
//! or remove it for good. What may be removed is decided in
//! `le_core::project::deleted`. Here every removal is listed and confirmed
//! first, and only the folders that were listed are handed on.
use super::{Browser, details::round_size, now_secs};
use crate::app::background::Background;
use crate::chrome::icon;
use crate::theme::pal;
use eframe::egui;
use le_core::project::deleted::{self, DeletedProject};
use le_ui::dialog;
use std::path::{Path, PathBuf};

const DEFAULT_DAYS: u32 = 30;

/// What a worker did, and the folder's contents afterwards.
struct Answer {
    list: Result<Vec<DeletedProject>, String>,
    done: Vec<String>,
    failed: Vec<String>,
    restored: bool,
}

struct Job {
    label: &'static str,
    /// The window stays until a change has finished, to say how it went.
    changes: bool,
    rx: Background<Answer>,
}

pub(super) struct Deleted {
    root: PathBuf,
    /// The projects and whether each is ticked. `None` until first read.
    rows: Option<Vec<(DeletedProject, bool)>>,
    days: u32,
    /// Exactly what the open confirmation lists.
    confirm: Option<Vec<DeletedProject>>,
    done: Vec<String>,
    problems: Vec<String>,
    job: Option<Job>,
    /// A project was deleted while the window was open: read the list again.
    stale: bool,
}

fn read(root: &Path) -> Result<Vec<DeletedProject>, String> {
    deleted::list(root).map_err(|e| e.to_string())
}

fn projects(n: usize) -> String {
    format!("{n} project{}", if n == 1 { "" } else { "s" })
}

fn size_text(project: &DeletedProject) -> String {
    project.size.map_or_else(|| "Unknown size".into(), round_size)
}

impl Browser {
    pub(super) fn open_deleted(&mut self, ctx: &egui::Context) {
        let Some(root) = self.root.clone() else { return };
        // A restore or a removal that is running keeps its window, and its report.
        if self.deleted.as_ref().is_some_and(|window| window.job.as_ref().is_some_and(|job| job.changes)) {
            return;
        }
        let mut window = Deleted {
            root,
            rows: None,
            days: DEFAULT_DAYS,
            confirm: None,
            done: Vec::new(),
            problems: Vec::new(),
            job: None,
            stale: false,
        };
        window.reload(ctx);
        self.deleted = Some(window);
    }

    pub(super) fn show_deleted(&mut self, ctx: &egui::Context) {
        let Some(window) = &mut self.deleted else { return };
        let restored = window.poll();
        if window.stale && window.job.is_none() && window.confirm.is_none() {
            window.stale = false;
            window.reload(ctx);
        }
        let mut open = true;
        let size = ctx.content_rect().size();
        dialog::window(ctx, "Deleted projects")
            .id(egui::Id::unique("browser-deleted-projects"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width((size.x - 60.).clamp(300., 700.))
            .show(ctx, |ui| window.contents(ui, (size.y - 300.).clamp(80., 380.)));
        window.confirmation(ctx);
        if !open && !window.job.as_ref().is_some_and(|job| job.changes) {
            self.deleted = None;
        }
        if restored {
            self.restore_hint = None;
            self.refresh();
        }
    }
}

impl Deleted {
    #[cfg(test)]
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Another project went to the bin.
    pub(super) fn list_changed(&mut self) {
        self.stale = true;
    }

    fn reload(&mut self, ctx: &egui::Context) {
        let root = self.root.clone();
        self.start(ctx, "Reading deleted projects…", false, move || Answer {
            list: read(&root),
            done: Vec::new(),
            failed: Vec::new(),
            restored: false,
        });
    }

    fn start(&mut self, ctx: &egui::Context, label: &'static str, changes: bool, work: impl FnOnce() -> Answer + Send + 'static) {
        self.done.clear();
        self.problems.clear();
        self.job = Some(Job { label, changes, rx: Background::spawn(ctx, "lt-deleted-projects", work) });
    }

    fn restore(&mut self, ctx: &egui::Context, project: DeletedProject) {
        let root = self.root.clone();
        self.start(ctx, "Restoring…", true, move || {
            let (mut done, mut failed) = (Vec::new(), Vec::new());
            match deleted::restore(&root, &project.folder) {
                Ok(path) => {
                    let folder = path.file_name().unwrap_or_default().to_string_lossy();
                    done.push(format!("{} is back in the projects folder as “{folder}”.", project.name));
                }
                Err(e) => failed.push(format!("{} was not restored: {e}", project.name)),
            }
            Answer { list: read(&root), restored: !done.is_empty(), done, failed }
        });
    }

    fn remove(&mut self, ctx: &egui::Context, chosen: Vec<DeletedProject>) {
        let root = self.root.clone();
        self.start(ctx, "Deleting permanently…", true, move || {
            let mut failed = Vec::new();
            for project in &chosen {
                if let Err(e) = deleted::remove(&root, &project.folder) {
                    failed.push(format!("{} was not fully deleted: {e}", project.name));
                }
            }
            let gone = chosen.len() - failed.len();
            let done = if gone > 0 { vec![format!("{} permanently deleted.", projects(gone))] } else { Vec::new() };
            Answer { list: read(&root), done, failed, restored: false }
        });
    }

    /// Take a finished job's answer. `true` when a project came back.
    fn poll(&mut self) -> bool {
        let Some(answer) = self.job.as_ref().and_then(|job| job.rx.poll()) else { return false };
        self.job = None;
        let Ok(answer) = answer else {
            // The list may be out of date: nothing can be chosen from it.
            self.rows = None;
            self.problems = vec!["Deleted projects could not be read. Close this window and open it again.".into()];
            return false;
        };
        self.done = answer.done;
        self.problems = answer.failed;
        match answer.list {
            Ok(list) => {
                let ticked = |p: &DeletedProject| self.rows.iter().flatten().any(|(old, on)| *on && old.folder == p.folder);
                self.rows = Some(list.into_iter().map(|p| (ticked(&p), p)).map(|(on, p)| (p, on)).collect());
            }
            Err(e) => {
                self.rows = None;
                self.problems.push(e);
            }
        }
        answer.restored
    }

    fn contents(&mut self, ui: &mut egui::Ui, height: f32) {
        ui.label("Projects you delete are kept here until you restore them or delete them permanently.");
        for line in &self.done {
            ui.colored_label(pal().success(), line);
        }
        if !self.problems.is_empty() {
            egui::ScrollArea::vertical().id_salt("deleted-problems").max_height(90.).show(ui, |ui| {
                for line in &self.problems {
                    ui.add(egui::Label::new(egui::RichText::new(line).color(ui.visuals().error_fg_color)).wrap());
                }
            });
        }
        if let Some(job) = &self.job {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.));
                ui.label(job.label);
            });
        }
        let idle = self.job.is_none();
        let Some(rows) = &mut self.rows else { return };
        if rows.is_empty() {
            ui.weak("There are no deleted projects.");
            return;
        }
        ui.separator();
        let mut restore = None;
        ui.add_enabled_ui(idle, |ui| {
            egui::ScrollArea::vertical().id_salt("deleted-rows").max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                for (project, ticked) in rows.iter_mut() {
                    ui.push_id(&project.folder, |ui| {
                        if row(ui, project, ticked) {
                            restore = Some(project.clone());
                        }
                    });
                }
            });
        });
        ui.separator();
        let chosen: Vec<_> = rows.iter().filter(|(p, on)| *on && p.problem.is_none()).map(|(p, _)| p.clone()).collect();
        let now = now_secs();
        let mut old = Vec::new();
        ui.horizontal_wrapped(|ui| {
            if dialog::danger(ui, "Delete permanently…", idle && !chosen.is_empty())
                .on_hover_text("Review the ticked projects, then remove them for good")
                .clicked()
            {
                self.confirm = Some(chosen);
            }
            ui.add_space(12.);
            let label = ui.label("Days");
            ui.add_enabled(idle, egui::DragValue::new(&mut self.days).range(1..=3650)).labelled_by(label.id);
            old = rows.iter().filter(|(p, _)| p.problem.is_none() && p.older_than(self.days, now)).map(|(p, _)| p.clone()).collect();
            let text = format!("Empty older than {} day{}…", self.days, if self.days == 1 { "" } else { "s" });
            if dialog::secondary(ui, &text, idle && !old.is_empty())
                .on_hover_text("Review every project deleted longer ago than this, ticked or not, then remove them for good")
                .clicked()
            {
                self.confirm = Some(std::mem::take(&mut old));
            }
        });
        if let Some(project) = restore {
            self.restore(ui.ctx(), project);
        }
    }

    /// The only way to a removal: the list of what goes, and a yes.
    fn confirmation(&mut self, ctx: &egui::Context) {
        let Some(list) = &self.confirm else { return };
        let (mut yes, mut no) = (false, false);
        let modal = dialog::modal(ctx, egui::Id::unique("browser-deleted-confirm")).show(ctx, |ui| {
            let size = ctx.content_rect().size();
            ui.set_width((size.x - 56.).clamp(220., 520.));
            ui.spacing_mut().item_spacing.y = 6.;
            ui.heading(format!("Permanently delete {}?", projects(list.len())));
            egui::ScrollArea::vertical()
                .id_salt("deleted-confirm-rows")
                .max_height((size.y - 260.).clamp(60., 320.))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for p in list {
                        ui.add(egui::Label::new(format!("{} · deleted {} · {}", p.name, p.deleted_text(), size_text(p))).wrap());
                        ui.add(egui::Label::new(egui::RichText::new(&p.folder).small().weak()).wrap());
                    }
                });
            let total = list.iter().filter_map(|p| p.size).fold(0u64, u64::saturating_add);
            let warning = format!("{} and all their versions, maps and files are removed. This cannot be undone.", round_size(total));
            crate::kit::notice(ui, icon::WARNING, pal().warning(), &warning);
            dialog::actions(ui, |ui| {
                no = dialog::secondary(ui, "Keep them", true).clicked();
                yes = dialog::danger(ui, "Delete permanently", true).clicked();
            });
        });
        if yes {
            if let Some(list) = self.confirm.take() {
                self.remove(ctx, list);
            }
        } else if no || modal.should_close() {
            self.confirm = None;
        }
    }
}

/// One project. Returns `true` when Restore was chosen.
fn row(ui: &mut egui::Ui, project: &DeletedProject, ticked: &mut bool) -> bool {
    let mut restore = false;
    ui.horizontal(|ui| {
        let tick = ui.add_enabled(project.problem.is_none(), egui::Checkbox::without_text(ticked));
        tick.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *ticked, format!("Select {}", project.name)));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let tip = if project.restorable {
                "Move it back into the projects folder. A taken name gets a number"
            } else {
                "The project file is missing, so it cannot be restored"
            };
            let button = ui.add_enabled(project.restorable, egui::Button::new("Restore"));
            restore = button.on_hover_text(tip).on_disabled_hover_text(tip).clicked();
            ui.add_sized([90., 24.], egui::Label::new(size_text(project)).truncate());
            ui.add_sized([130., 24.], egui::Label::new(project.deleted_text()).truncate()).on_hover_text("When it was deleted (UTC)");
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if project.problem.is_some() {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(16., 18.), egui::Sense::hover());
                    crate::kit::glyph(ui, r.center(), icon::WARNING, 12., pal().warning());
                }
                let tip = match &project.problem {
                    Some(why) => format!("{}\nIt cannot be deleted from here: {why}", project.folder),
                    None => project.folder.clone(),
                };
                ui.add(egui::Label::new(&project.name).truncate()).on_hover_text(tip);
            });
        });
    });
    restore
}
