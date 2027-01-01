//! The find window's wider scopes: supply every open window's image, and show
//! a hit in the window or version it was found in.
use super::*;
use crate::Screen;
use crate::app::document::ImageSession;
use crate::find_ui::WindowImage;

impl Windows {
    /// Copy what each open editor shows, for window `from` to search.
    pub(super) fn find_in_windows(&mut self, ctx: &egui::Context, from: u64) {
        let Some(plan) = self.app(from).and_then(|a| a.tools.find.wide.take_plan()) else { return };
        let images = std::iter::once((0, &self.first))
            .chain(self.others.iter().map(|o| (o.id, &o.app)))
            // Workspace itself, a start screen and a project list hold no image.
            .filter(|(_, app)| matches!(app.screen, Screen::Editor | Screen::ProjectsOverEditor))
            .map(|(id, app)| WindowImage::of(&plan, id, name_of(app), app, app.session_project(&self.projects)))
            .collect();
        if let Some(app) = self.app(from) {
            app.tools.find.wide.search_windows(ctx, plan, images);
        }
    }

    /// Bring window `id` to the front at `at`, if it still shows the image that was
    /// searched. `searched` is that image and its revision at the time: after an
    /// edit the address is still shown, with a note that the hit may not be there.
    pub(super) fn go_to_window(&mut self, ctx: &egui::Context, from: u64, id: u64, searched: (ImageSession, u64), at: usize) {
        let (session, revision) = searched;
        if let Some(app) = self.app(id).filter(|a| a.grid.session == session) {
            app.screen = app.screen.dismiss_browser();
            app.grid.jump(at);
            if app.grid.image.revision() != revision {
                app.grid.note = Some("This window was edited after the search, so the hit may have changed. Search again.".into());
            }
            self.focus_editor(ctx, id);
        } else if let Some(app) = self.app(from) {
            app.grid.note = Some("That window was closed or shows another image now. Search again.".into());
        }
    }

    /// Open a version, or the window that already shows it, at `at` of `element`.
    /// A project that must first be updated goes there once that is accepted.
    pub(super) fn open_version_at(&mut self, ctx: &egui::Context, from: u64, root: PathBuf, version: String, element: String, at: usize) {
        if !self.first.workspace.enabled {
            // The synthetic benchmark shell has no Workspace: the version takes this window.
            if let Some(app) = self.app(from).filter(|a| same_project(a, &root)) {
                app.work_from_version(&version);
                if app.project.as_ref().is_some_and(|p| p.versions().working_base_version_id == version) {
                    self.jump_in_memory(from, &element, at);
                }
            }
            return;
        }
        let id = self.open_document(ctx, root, Some(version));
        if id != 0 {
            self.select_open_memory(id, &element, None);
            self.jump_in_memory(id, &element, at);
        }
    }

    /// Go to `at` in window `id`, only if it shows `element`: a pending form can keep it on another memory.
    pub(super) fn jump_in_memory(&mut self, id: u64, element: &str, at: usize) {
        let app = if id == 0 { Some(&self.first) } else { self.others.iter().find(|o| o.id == id).map(|o| &o.app) };
        let shown = app.is_some_and(|a| {
            a.session_project(&self.projects)
                .and_then(|p| p.manifest().elements.get(a.grid.element_index))
                .is_some_and(|e| e.element_id == element)
        });
        if shown && let Some(app) = self.app(id) {
            app.grid.jump(at);
        }
    }
}
