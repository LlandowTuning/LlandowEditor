//! Project ownership for native editor viewports. The desktop owns one writer
//! per folder. An editor borrows the matching draft for a synchronous UI pass.
//! Only the grid, undo history and view state stay with the viewport.
use super::*;
use crate::Screen;
use crate::app::launch::{Inbox, Request};
use crate::workspace::{OpenEditor, Page, WorkspaceVersion};

impl EditorWindow {
    /// Only Workspace owns the live settings and plugin registry. Lend both
    /// together for one synchronous operation, including opens from scripts.
    pub(super) fn with_desktop_services<R>(&mut self, desktop: &mut Self, run: impl FnOnce(&mut Self) -> R) -> R {
        std::mem::swap(&mut desktop.settings, &mut self.settings);
        desktop.plugins.swap_manager(&mut self.plugins);
        let result = run(self);
        desktop.plugins.swap_manager(&mut self.plugins);
        std::mem::swap(&mut desktop.settings, &mut self.settings);
        result
    }

    pub(super) fn session_project<'a>(&'a self, projects: &'a HashMap<PathBuf, Project>) -> Option<&'a Project> {
        self.project.as_ref().or_else(|| projects.get(&self.session.document.as_ref()?.root))
    }

    fn refresh_shared_state(&mut self, p: &Project) {
        if self.session.seen_packs != p.pack_generation() {
            self.maps.shared_packs_changed(p);
            self.maps.sync_bands(Some(p), &mut self.grid);
        }
        if self.session.seen_versions.as_deref() != p.versions_fingerprint() {
            self.versions.refresh();
            self.tools.props.refresh_identities();
        }
        if self.session.seen_original != p.versions().original_version_id
            && self.compare.side_b.is_none()
            && let Some(original) = p.original(p.active_index())
        {
            self.grid.show_original_baseline(original);
        }
        if self.session.seen_manifest.as_deref() != p.manifest_fingerprint() {
            self.source = format!("{}  ·  {}", p.manifest().name, p.root().display());
            self.grid.marks.addresses = le_core::address::AddressMap::of(p.active_element());
        }
        if p.is_writable() && !self.grid.bookmarks.changed {
            let element = &p.active_element().element_id;
            self.grid.bookmarks.load(p.bookmarks().iter().filter(|b| &b.element_id == element).map(|b| (b.slot, b.offset as usize)));
        }
    }
}

impl Windows {
    pub(crate) fn accept_launches(&mut self, mut inbox: Option<Inbox>, additional_projects: Vec<PathBuf>) {
        if let Some(source) = &mut inbox {
            source.listen(&self.first.ctx);
        }
        self.inbox = inbox;
        self.additional_projects = additional_projects;
    }

    /// Run after the initial open and any launch check. Use the same writer
    /// and editor registration path for desktop, script and command-line opens.
    pub(super) fn receive_launches(&mut self, ctx: &egui::Context) {
        if self.exit_requested || self.closing.is_some() || ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        for root in std::mem::take(&mut self.additional_projects) {
            self.open_document(ctx, root, None);
        }
        if let Some(inbox) = &mut self.inbox {
            // Hold the next creation on disk until it can enter review directly.
            // A pending file may itself become an import after provider discovery.
            let can_create = !self.first.import_busy()
                && self.first.tools.chips.is_none()
                && self.first.tools.deferred.is_none()
                && self.first.session.pending_project.is_none()
                && !self.first.plugins.is_checking();
            match inbox.take(ctx, can_create) {
                Ok(Some(request)) => self.open_request(ctx, request),
                Ok(None) => {}
                Err(e) => self.first.report_problem(format!("Could not read a Workspace launch request. {e}")),
            }
        }
    }

    pub(super) fn open_request(&mut self, ctx: &egui::Context, request: Request) {
        match request {
            Request::Workspace => self.focus_editor(ctx, 0),
            Request::Projects(paths) => {
                for path in paths {
                    self.open_document(ctx, path, None);
                }
            }
            Request::Create { root, bin } => {
                if let Some(id) = self.window_of(&root) {
                    self.focus_editor(ctx, id);
                    return;
                }
                self.show_workspace(ctx, Page::Projects);
                self.first.request_creation(bin, Some(root));
            }
            Request::Binary(path) if crate::project::ltpack::is_pack(&path) => {
                self.show_workspace(ctx, Page::Projects);
                self.first.open_pack(path);
            }
            Request::Binary(path) => {
                if let Some(o) = self.others.iter().find(|o| {
                    o.app.session.document.is_none()
                        && !o.app.source.is_empty()
                        && crate::app::session::same_path(Path::new(&o.app.source), &path)
                }) {
                    self.focus_editor(ctx, o.id);
                    return;
                }
                match crate::app::startup::read_binary(&path) {
                    Ok(bytes) => {
                        let mut app = blank(ctx, &self.first);
                        app.grid = HexGrid::new(Image::new(bytes));
                        app.grid.set_zoom(self.first.settings.zoom);
                        app.source = path.display().to_string();
                        app.screen = Screen::Editor;
                        self.add_editor(ctx, app);
                    }
                    Err(error) => {
                        self.show_workspace(ctx, Page::OpenProjects);
                        self.first.report_problem(error);
                    }
                }
            }
        }
    }

    pub(crate) fn with_workspace(mut first: EditorWindow) -> Self {
        first.workspace.enabled = true;
        Self::new(first)
    }

    pub(super) fn show_workspace(&mut self, ctx: &egui::Context, page: Page) {
        self.first.workspace.page = page;
        self.focus_editor(ctx, 0);
    }

    pub(super) fn focus_editor(&mut self, ctx: &egui::Context, id: u64) {
        if id != 0 {
            let Some(o) = self.others.iter_mut().find(|o| o.id == id) else { return };
            o.closing = false;
            self.last_active = Some(id);
        }
        ctx.send_viewport_cmd_to(viewport_of(id), ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd_to(viewport_of(id), ViewportCommand::Focus);
        ctx.request_repaint();
    }

    pub(super) fn mark_close(&mut self, id: u64) {
        if let Some(o) = self.others.iter_mut().find(|o| o.id == id) {
            o.closing = true;
        }
    }

    /// Normalize only on requests, never in the frame loop (folders may be on a share).
    fn project_key(&self, root: &Path) -> Option<PathBuf> {
        if self.projects.contains_key(root) {
            return Some(root.to_owned());
        }
        self.projects.keys().find(|r| crate::app::session::same_path(r, root)).cloned()
    }

    pub(super) fn save_project_log(&mut self, write: &crate::project::logs::Write) {
        let result = match self.project_key(&write.root) {
            Some(root) => write.save(self.projects.get_mut(&root).unwrap()),
            None => write.save_closed(),
        };
        if result.is_ok() {
            self.refresh_recording_lists(&write.root);
        }
        self.first.log_saved(write, result);
    }

    pub(super) fn refresh_recording_lists(&mut self, path: &Path) {
        let Some(root) = self.project_key(path) else { return };
        let project = &self.projects[&root];
        for o in &mut self.others {
            if o.app.session.document.as_ref().is_some_and(|d| d.root == root) {
                o.app.versions.refresh();
                o.app.maps.refresh_project_log(project);
                o.app.logs.refresh(project);
                o.app.ctx.request_repaint();
            }
        }
    }

    pub(super) fn update_properties(&mut self, path: &Path, values: &std::collections::BTreeMap<String, String>) {
        let Some(root) = self.project_key(path) else {
            self.first.save_properties(path, values);
            return;
        };
        let result = self.projects.get_mut(&root).unwrap().set_properties(values);
        if let Err(e) = result {
            self.first.report_problem(format!("The properties were not saved: {e}"));
        } else if let Some(browser) = &mut self.first.browser {
            browser.problem = None;
            browser.project_changed(&root);
        }
    }

    pub(super) fn acquire(&mut self, id: u64) -> bool {
        let Some(o) = self.others.iter_mut().find(|o| o.id == id) else { return id == 0 || id == SHADOW };
        let app = &mut o.app;
        let Some(document) = &app.session.document else { return true };
        if app.project.is_some() {
            return true;
        }
        let Some(mut p) = self.projects.remove(&document.root) else {
            return false;
        };
        if let Err(e) = p.activate_draft(&document.version_id) {
            self.projects.insert(document.root.clone(), p);
            self.first.report_problem(format!("Could not select {}: {e}", document.version));
            return false;
        }
        if !p.set_active_index(app.grid.element_index) {
            self.projects.insert(document.root.clone(), p);
            self.first.report_problem("The editor's memory is no longer available.".into());
            return false;
        }
        app.refresh_shared_state(&p);
        app.project = Some(p);
        true
    }

    pub(super) fn park(&mut self, id: u64) {
        let Some(o) = self.others.iter_mut().find(|o| o.id == id && o.app.session.managed) else { return };
        let app = &mut o.app;
        app.collect_map_history();
        let Some(p) = app.project.take() else { return };
        let root = p.root().to_owned();
        let version_id = &p.versions().working_base_version_id;
        let mut version = p.version(version_id).map_or_else(|| version_id.clone(), |v| v.name.clone());
        if version_id == &p.versions().original_version_id && version != "Original" {
            version.push_str(" [Original]");
        }
        // Only compare the image to its saved parent when bytes might have
        // changed. Scanning a whole file in every idle viewport is expensive.
        let revision = (app.grid.session, app.grid.image.revision());
        let dirty = match &app.session.document {
            Some(old) if app.session.checked_draft == Some(revision) && &old.version_id == version_id => old.dirty,
            _ => p.has_draft_changes(version_id),
        };
        app.session.checked_draft = Some(revision);
        let doc = OpenEditor {
            id,
            colour: app.shell.chrome.window_colour,
            root: root.clone(),
            project: p.manifest().name.clone(),
            version_id: version_id.clone(),
            version,
            dirty,
            writable: p.is_writable(),
            sync: app.session.sync_position,
            row_filter_active: app.grid.row_filter_active(),
            sync_offset: app.session.sync_offset,
            offset: app.grid.cursor,
        };
        let versions_changed = app.session.seen_versions.as_deref() != p.versions_fingerprint();
        let packs_changed = app.session.seen_packs != p.pack_generation();
        let metadata_changed = app.session.seen_manifest.as_deref() != p.manifest_fingerprint();
        // The two Workspace views share the live document. A second writer
        // or a scan of any of its parent directories is never needed.
        let trees = &mut self.first.workspace.trees;
        if versions_changed || !trees.contains_key(&root) {
            let drafts: std::collections::HashSet<_> = p.draft_versions().into_iter().collect();
            let rows = crate::project::versions::version_tree(&p)
                .map(|(depth, v)| WorkspaceVersion {
                    depth,
                    id: v.version_id.clone(),
                    name: v.name.clone(),
                    original: v.version_id == p.versions().original_version_id,
                    draft: drafts.contains(&v.version_id) && p.has_draft_changes(&v.version_id),
                })
                .collect();
            trees.insert(root.clone(), rows);
            self.first.ctx.request_repaint();
        }
        if versions_changed || metadata_changed || app.session.document.is_none() {
            self.first
                .workspace
                .open_list
                .get_or_insert_with(crate::browser::Browser::for_open_projects)
                .update_open(&root, p.browser_summary());
            self.first.ctx.request_repaint();
            app.session.seen_manifest = p.manifest_fingerprint().map(str::to_owned);
            if let Some(browser) = self.first.browser.as_mut() {
                browser.project_changed(&root);
            }
            app.session.seen_versions = p.versions_fingerprint().map(str::to_owned);
        }
        if versions_changed || metadata_changed || packs_changed || app.session.document.as_ref() != Some(&doc) {
            app.ctx.request_repaint();
        }
        app.session.seen_original.clone_from(&p.versions().original_version_id);
        app.session.seen_packs = p.pack_generation();
        app.session.document = Some(doc);
        // Checksum block definitions belong to the project. Reports and
        // pending corrections are meaningful only for one working image.
        if std::mem::take(&mut app.tools.checksums.blocks_saved) {
            for peer in &mut self.others {
                if peer.id != id && peer.app.session.document.as_ref().is_some_and(|d| d.root == root) {
                    peer.app.tools.checksums.refresh_from_peer(&p, peer.app.grid.element_index);
                    peer.app.ctx.request_repaint();
                }
            }
        }
        let previous = self.projects.insert(root, p);
        debug_assert!(previous.is_none(), "only one session can own a project");
    }

    /// Opening the same version twice focuses its existing window, including
    /// Original. A different version is activated inside the existing writer.
    pub(super) fn select_open_memory(&mut self, id: u64, element: &str, targets: Option<Box<crate::browser::SavedMatches>>) {
        if id == 0 || !self.acquire(id) {
            return;
        }
        if let Some(o) = self.others.iter_mut().find(|o| o.id == id) {
            let app = &mut o.app;
            let index = app.project.as_ref().and_then(|p| p.manifest().elements.iter().position(|e| e.element_id == element));
            if let Some(index) = index {
                app.with_desktop_services(&mut self.first, |editor| {
                    if editor.switch_element(index)
                        && let Some(hits) = targets
                        && hits.reveal(editor)
                    {
                        editor.tools.saved_matches = Some(hits);
                    }
                });
            } else {
                app.report_problem("The selected memory was removed from the project.".into());
            }
        }
        self.park(id);
    }

    pub(super) fn open_document(&mut self, ctx: &egui::Context, path: PathBuf, version: Option<String>) -> u64 {
        self.open_expected(ctx, path, version, None)
    }

    pub(super) fn open_expected(&mut self, ctx: &egui::Context, path: PathBuf, version: Option<String>, expected: Option<&str>) -> u64 {
        let start = Instant::now();
        let key = self.project_key(&path);
        let cursor = self.first.session.restore_cursor.take();
        let mut sibling = None;
        let matches = |p: &Project| {
            expected.is_none_or(|id| p.manifest().project_id == id && version.as_ref().is_none_or(|v| p.version(v).is_some()))
        };
        if let Some(root) = &key {
            if !matches(&self.projects[root]) {
                return 0;
            }
            let mut existing = None;
            for o in &self.others {
                let Some(d) = o.app.session.document.as_ref().filter(|d| d.root == *root) else { continue };
                sibling = Some((o.app.session.map_history.clone(), o.app.maps.deleted_off.clone()));
                if version.as_ref().is_none_or(|v| *v == d.version_id) && (existing.is_none() || Some(o.id) == self.last_active) {
                    existing = Some(o.id);
                }
            }
            if let Some(id) = existing {
                self.focus_editor(ctx, id);
                return id;
            }
        }
        let mut project = if let Some(root) = &key {
            self.projects.remove(root).unwrap()
        } else {
            match Project::open(&path) {
                Ok(p) if matches(&p) => p,
                Ok(_) => return 0,
                Err(error) => {
                    self.show_workspace(ctx, Page::Projects);
                    self.first.report_problem(format!("Could not open {}: {error}", path.display()));
                    return 0;
                }
            }
        };
        // A stale preference must not prevent a project from opening.
        let restore = cursor.and(self.first.settings.last_version.as_deref()).filter(|id| project.version(id).is_some());
        if let Some(target) = version.as_deref().or(restore) {
            let previous = project.versions().working_base_version_id.clone();
            let switch = key.is_none() && project.is_writable() && !project.other_draft(target) && !project.has_working_changes();
            let result = if switch { project.switch_working_copy(target) } else { project.activate_draft(target) };
            if let Err(error) = result {
                if let Some(root) = key {
                    self.projects.insert(root, project);
                }
                self.show_workspace(ctx, Page::Projects);
                self.first.report_problem(format!("Could not open that version: {error}"));
                return 0;
            }
            if key.is_none() && previous != target {
                project.release_draft(&previous);
            }
        }
        let mut app = blank(ctx, &self.first);
        let first_editor = sibling.is_none();

        app.with_desktop_services(&mut self.first, |editor| editor.install_draft(project, start, cursor, None, first_editor));
        if let Some((history, disabled)) = sibling {
            app.session.map_history = history;
            app.maps.deleted_off = disabled;
        }
        self.add_editor(ctx, app)
    }

    fn add_editor(&mut self, ctx: &egui::Context, app: EditorWindow) -> u64 {
        let id = self.register_editor(app);
        self.park(id);
        self.focus_editor(ctx, id);
        self.remember_active(true);
        id
    }

    /// Startup binaries and completed project wizards create their document in
    /// the primary window. Move it once, keeping the browser and services here.
    pub(super) fn lift_document(&mut self, ctx: &egui::Context) {
        if !self.first.workspace.enabled
            || (self.first.project.is_none() && !matches!(self.first.screen, Screen::Editor | Screen::ProjectsOverEditor))
        {
            return;
        }
        let mut app = blank(ctx, &self.first);
        let root = &mut self.first;
        macro_rules! transfer {
            ($($field:ident),+) => { $(std::mem::swap(&mut root.$field,&mut app.$field);)+ };
        }
        transfer!(grid, plot, show_plot, split, source, project, project_problem, versions, identity, compare, notes, maps, tools);
        root.plugins.move_document_to(&mut app.plugins);
        app.session.view_saved = root.session.view_saved.take();
        app.session.view_retry_at = root.session.view_retry_at.take();
        app.timing.load_ms = root.timing.load_ms.take();
        app.screen = Screen::Editor;
        root.screen = if root.browser.is_some() { Screen::Projects } else { Screen::Start };
        self.add_editor(ctx, app);
    }

    pub(super) fn remember_active(&mut self, force: bool) {
        if !self.first.workspace.enabled || (!force && self.first.session.saved.elapsed().as_secs() < 3) {
            return;
        }
        let Some(o) = self.others.iter().find(|o| Some(o.id) == self.last_active) else { return };
        let Some(doc) = &o.app.session.document else { return };
        let element =
            self.projects.get(&doc.root).and_then(|p| p.manifest().elements.get(o.app.grid.element_index)).map(|e| e.element_id.as_str());
        let s = &mut self.first.settings;
        if s.last_project.as_ref() != Some(&doc.root)
            || s.last_version.as_ref() != Some(&doc.version_id)
            || s.last_element.as_deref() != element
            || s.last_cursor != o.app.grid.cursor
        {
            s.last_version = Some(doc.version_id.clone());
            s.last_element = element.map(str::to_owned);
            s.last_project = Some(doc.root.clone());
            s.last_cursor = o.app.grid.cursor;
            s.save();
        }
        self.first.session.saved = Instant::now();
    }

    pub(super) fn retire_closed(&mut self, ctx: &egui::Context) {
        if self.link.as_ref().is_some_and(|link| self.others.iter().any(|o| o.closing && link.windows.contains(&o.id))) {
            self.unlink();
        }
        // Only after every close check succeeds, drain the live dialogs of
        // each retiring editor. Other versions can have the very same map open.
        let mut closed = Vec::new();
        self.others.retain_mut(|o| {
            if !o.closing {
                return true;
            }
            o.app.maps.close_editor_maps(ctx);
            if let Some(doc) = o.app.session.document.take() {
                closed.push(doc);
            }
            false
        });
        for doc in closed {
            // A close can consume a recovery journal without altering the tree.
            self.first.workspace.trees.remove(&doc.root);
            let survivor = self.others.iter().filter_map(|o| o.app.session.document.as_ref()).find(|d| d.root == doc.root);
            if let Some(d) = survivor {
                if let Some(p) = self.projects.get_mut(&doc.root)
                    && p.activate_draft(&d.version_id).is_ok()
                {
                    p.release_draft(&doc.version_id);
                }
            } else {
                if let Some(list) = &mut self.first.workspace.open_list {
                    list.remove_open(&doc.root);
                }
                // A saved comparison in another project's editor can also
                // hold a read-only view of this project after its last window.
                if self.compares_saved_project(&doc.root) {
                    self.unlink();
                }
                if let Some(p) = self.projects.remove(&doc.root) {
                    p.close();
                }
            }
            if let Some(b) = self.first.browser.as_mut() {
                b.project_changed(&doc.root);
            }
        }
        if self.first.workspace.enabled && !self.others.iter().any(|o| Some(o.id) == self.last_active) {
            self.last_active = self.others.last().map(|o| o.id);
            if self.others.is_empty() {
                self.first.settings.last_project = None;
                self.first.settings.last_version = None;
                self.first.settings.last_element = None;
                self.first.settings.last_cursor = 0;
                self.first.settings.save();
                self.focus_editor(ctx, 0);
            } else {
                self.remember_active(true);
            }
        }
        ctx.request_repaint();
    }

    pub(super) fn link_editors(&mut self, a: u64, b: u64) {
        if a == b || self.first.workspace.enabled && (a == 0 || b == 0) {
            return;
        }
        let mut sync = false;
        for id in [a, b] {
            let Some(app) = self.app(id) else { return };
            sync |= app.session.sync_position;
        }
        self.unlink();
        let mut link = crate::compare::link::Link::new(a, b);
        link.connect = !sync;
        link.sync_offset = self.sync_delta([a, b]);
        self.link = Some(link);
        let layout = self.first.settings.compare_window.clone();
        self.compare_window = self.app(a).map(|app| crate::compare::link_window::CompareWindow::with_layout(layout, &app.maps.controls));
    }
}
