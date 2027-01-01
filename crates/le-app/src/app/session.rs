//! Document lifecycle. Flush before replacing the current project, and keep
//! it alive until its replacement is ready. A version switch keeps the lock.

use crate::*;
use std::path::{Path, PathBuf};

pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

pub(crate) fn project_grid(project: &Project, zoom: f32) -> HexGrid {
    let image = Image::with_baseline(
        project.original(project.active_index()).unwrap_or_default().to_vec(),
        project.working(project.active_index()).unwrap_or_default().to_vec(),
    )
    .expect("the working copy has the original's length");
    let mut grid = HexGrid::new(image);
    grid.set_zoom(zoom);
    grid.element_index = project.active_index();
    let element = project.active_element();
    grid.marks.addresses = le_core::address::AddressMap::of(element);
    grid.bookmarks.load(project.bookmarks().iter().filter(|b| b.element_id == element.element_id).map(|b| (b.slot, b.offset as usize)));
    grid
}

impl EditorWindow {
    /// Submit changes against their original element before replacing the
    /// grid, cancel pending previews and rebind all document tools together.
    pub(crate) fn switch_element(&mut self, index: usize) -> bool {
        let Some(p) = self.project.as_ref() else { return false };
        if self.grid.element_index == index {
            return true;
        }
        if p.original(index).is_none() || p.working(index).is_none() {
            self.report_problem("This memory is unavailable.".into());
            return false;
        }
        if let Some(name) = self
            .pending_document_form()
            .or_else(|| self.versions.has_pending_form().then_some("the version edit"))
            .or_else(|| self.maps.has_pending_map_operation().then_some("the map review"))
        {
            self.report_problem(format!("Finish {name} before changing memory."));
            return false;
        }
        if !self.flush_document() || !self.project.as_mut().is_some_and(|p| p.set_active_index(index)) {
            return false;
        }
        self.reload_image();
        self.grid.move_cursor(0, false);
        self.grid.note = Some("Memory changed. Edits are kept in the working version. Undo starts here.".into());
        true
    }

    /// Stop the transition on a rejected edit or failed flush. In particular,
    /// the project lock and unsaved working image stay with this window.
    pub(crate) fn flush_document(&mut self) -> bool {
        if self.project.is_none() {
            return true;
        }
        if self.notes.has_failed_draft() {
            self.screen = Screen::Editor;
            self.shell.chrome.backstage = false;
            self.report_problem("The note could not be saved. Retry or cancel the draft before leaving this project.".into());
            return false;
        }
        if !self.pass_edits_to_project() {
            if let Some(problem) = self.project_problem.clone() {
                if self.project.as_ref().is_some_and(|p| p.journal_failure().is_some()) {
                    self.offer_recovery(problem);
                } else {
                    self.report_problem(problem);
                }
            }
            return false;
        }
        if let Some(project) = &self.project
            && let Err(e) = project.flush()
        {
            self.offer_recovery(format!("Could not save the current project's edits: {e}"));
            return false;
        }
        self.save_bookmarks();
        self.save_view();
        true
    }

    /// No job, proposal, dialog or comparison can target a replacement image.
    /// This also runs on changes of working version within the same project.
    fn discard_image_state(&mut self) {
        if let Some(request) = &mut self.session.paste {
            request.at = None;
        }
        self.tools = DocumentTools::new(&self.settings);
        self.plugins.discard_document();
        // Retire native viewports before reset loses their IDs, including
        // when a version is saved or switched without closing the editor.
        self.maps.close_editor_maps(&self.ctx);
        self.maps.reset();
        self.notes.reset();
        self.compare.forget();
        self.versions = Default::default();
        self.plot = Default::default();
        self.asks.retain(|ask| matches!(ask, windows::Ask::NewWindow(_)));
        // The first load in a new window can already have a pending link.
        if self.project.is_some() {
            self.session.unlink |= self.link.take().is_some();
        }
    }

    fn replace_document(&mut self, project: Option<Project>, grid: HexGrid) {
        self.discard_image_state();
        if let Some(previous) = self.project.take() {
            previous.close();
        }
        self.project = project;
        self.grid = grid;
        self.tools.checksums.load(self.project.as_ref());
        self.show_plot = true;
        self.maps.show_list = true;
        self.source.clear();
        self.timing.load_ms = None;
        self.project_problem = None;
        self.identity = Default::default();
        self.session.recovery = None;
        self.session.view_saved = None;
        self.session.view_retry_at = None;
        self.session.pending_project = None;
        self.session.restore_cursor = None;
        self.shell.chrome.backstage = false;
        self.screen = Screen::Editor;
    }

    /// Open paths from startup, the browser, recent list or a drop. The
    /// boolean lets Open at version stop on error before changing anything.
    pub(crate) fn load_project(&mut self, target: ProjectTarget) -> bool {
        if (self.workspace.enabled || self.session.managed)
            && let ProjectTarget::Open(root) = &target
        {
            self.asks.push(windows::Ask::NewWindow(Some(root.clone())));
            return false;
        }
        let cursor = self.session.restore_cursor.take();
        if let ProjectTarget::Open(root) = &target
            && self.project.as_ref().is_some_and(|p| same_path(p.root(), root))
        {
            self.screen = Screen::Editor;
            return true;
        }
        if !self.flush_document() {
            return false;
        }
        let start = Instant::now();
        let opened = match &target {
            ProjectTarget::Open(root) => Project::open(root),
            ProjectTarget::Create { root, bin } => {
                self.request_creation(bin.clone(), Some(root.clone()));
                return false;
            }
            ProjectTarget::Pack(path) => {
                self.open_pack(path.clone());
                return false;
            }
        };
        match opened {
            Ok(project) => {
                self.install_project(project, start, cursor, None);
                true
            }
            Err(e) => {
                self.report_problem(format!("Could not open: {e}"));
                false
            }
        }
    }

    pub(crate) fn install_project(
        &mut self,
        project: Project,
        start: Instant,
        cursor: Option<usize>,
        identifying: Option<crate::services::ident::Running>,
    ) {
        self.install_draft(project, start, cursor, identifying, true);
    }

    pub(crate) fn install_draft(
        &mut self,
        mut project: Project,
        start: Instant,
        cursor: Option<usize>,
        identifying: Option<crate::services::ident::Running>,
        first_editor: bool,
    ) {
        let root = project.root().to_path_buf();
        let mut cursor = cursor;
        if cursor.is_some()
            && let Some(id) = &self.settings.last_element
        {
            if let Some(index) = project.manifest().elements.iter().position(|e| &e.element_id == id) {
                project.set_active_index(index);
            } else {
                cursor = None;
            }
        }
        let view = project.view_settings().cloned();
        let grid = project_grid(&project, self.settings.zoom);
        self.replace_document(Some(project), grid);
        let project = self.project.as_ref().expect("just installed");
        if let Some(b) = &mut self.browser {
            b.problem = None;
            b.project_changed(&root);
        }
        self.source = format!("{}  ·  {}", project.manifest().name, root.display());
        self.timing.load_ms = Some(start.elapsed().as_secs_f64() * 1e3);
        let report = project.report();
        let messages: Vec<_> = [
            report.dropped_torn_edit.then(|| "an edit interrupted by a crash was not kept; every acknowledged edit was".to_string()),
            report.journal_note.clone(),
            report.refused_files_message(),
            report.newer_files_message(),
        ]
        .into_iter()
        .flatten()
        .collect();
        self.project_problem = (!messages.is_empty()).then(|| messages.join(". "));
        // Restore the saved result once on open. The title bar can then use
        // the same note as a fresh answer without reading identity.json per frame.
        if let Some(outcome) = project.identity().and_then(|raw| le_services::identify::Outcome::from_saved(&raw)) {
            self.identity.note = Some(crate::services::ident::describe(&outcome));
            if first_editor {
                self.plugins.queue_identification_maps(&outcome);
            }
        }
        if let Some(running) = identifying {
            // The request began before Create. Keep its reply even if this
            // editor switches projects or closes while the request is in flight.
            crate::services::ident::adopt(&mut self.application.queue_mut(), project, running);
        } else if first_editor {
            self.identify_on_open();
        }
        // Back as it was last looked at: data type, byte order, layout, panes.
        // A project never looked at opens as the preferences say.
        match &view {
            Some(v) => self.apply_view(v),
            None => {
                let mut v = self.grid.view.clone();
                v.mode = self.settings.new_mode();
                v.prefer_hilo = self.settings.new_hilo;
                self.grid.set_view(v);
            }
        }
        self.session.view_saved = view;
        self.session.view_retry_at = None;
        // With no saved view, a known CPU sets the byte order (ADR-4).
        let mut v = self.grid.view.clone();
        if let Some(p) = &self.project
            && self.identity.byte_order.opened(p, &mut v)
        {
            self.grid.set_view(v);
        }
        // Reopened from the last session: the cursor goes back where it was.
        if let Some(at) = cursor.filter(|&at| at < self.grid.image.len()) {
            self.grid.move_cursor(at as i64, false);
        }
        if self.session.secondary {
            // Add to the shared recent list without changing what the
            // primary window reopens. Restore it before the single save.
            let last = (self.settings.last_project.take(), self.settings.last_cursor, self.settings.last_element.take());
            self.settings.opened(&root);
            (self.settings.last_project, self.settings.last_cursor, self.settings.last_element) = last;
        } else {
            self.settings.opened(&root);
            self.settings.last_cursor = self.grid.cursor;
            self.settings.last_element = self.project.as_ref().map(|p| p.active_element().element_id.clone());
        }
        self.settings.save();
        self.session.saved = Instant::now();
        self.look_for_definitions();
    }

    /// Open a project from the recent list; one that has gone leaves the list.
    pub(crate) fn open_recent(&mut self, path: PathBuf) {
        if self.project.as_ref().is_some_and(|p| p.root() == path) {
            self.screen = Screen::Editor;
            return;
        }
        if !path.is_dir() {
            self.settings.prune_recent();
            self.settings.save();
            self.report_problem(format!("{} is no longer there", path.display()));
            return;
        }
        self.load_project(ProjectTarget::Open(path));
    }

    pub(crate) fn close_project(&mut self) {
        if self.project.is_none() || !self.flush_document() {
            return;
        }
        if self.session.managed {
            self.asks.push(windows::Ask::CloseSelf);
        } else {
            self.release_project();
        }
    }

    fn release_project(&mut self) {
        let browsing = self.screen.browsing();
        self.replace_document(None, HexGrid::new(Image::new(vec![0])));
        if !self.session.secondary {
            self.settings.last_project = None;
            self.settings.last_cursor = 0;
            self.settings.last_element = None;
            self.settings.save();
        }
        self.screen = if browsing { Screen::Projects } else { Screen::Start };
    }

    fn offer_recovery(&mut self, problem: String) {
        self.shell.chrome.backstage = false;
        self.session.recovery.get_or_insert_with(|| Recovery { error: problem.clone(), copy: None });
        self.report_problem(problem);
        self.ctx.request_repaint();
    }

    /// A stopped journal cannot be reopened for writes in place. Never
    /// repeat the switch automatically or discard edits on a second Close.
    pub(crate) fn show_recovery(&mut self, ctx: &egui::Context) -> bool {
        let Some(recovery) = self.session.recovery.as_mut() else { return false };
        let mut discard = false;
        let mut cancel = false;
        use le_ui::dialog;
        let modal = dialog::modal(ctx, egui::Id::unique(("journal-recovery", ctx.viewport_id()))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 56.).clamp(180., 460.));
            ui.spacing_mut().item_spacing.y = 7.;
            ui.heading("The project could not be saved");
            ui.add(egui::Label::new(&self.source).wrap());
            kit::notice(ui, chrome::icon::WARNING, ui.visuals().error_fg_color, &recovery.error);
            ui.label("Closing now will lose any edits that have not reached disk.");
            ui.label(format!(
                "A recovery file contains the {} bytes currently shown for the active memory. It excludes other elements, maps and project history. Checksums are unchecked.",
                self.grid.image.len()
            ));
            if dialog::secondary(ui, "Save current bytes as a new .bin…", true).clicked()
                && let Some(path) = rfd::FileDialog::new().set_title("Save current bytes").set_file_name("recovered.bin").add_filter("Binary", &["bin"]).save_file()
            {
                recovery.copy = Some(save_recovery(&path, self.grid.image.data()).map(|_| path));
            }
            match &recovery.copy {
                Some(Ok(path)) => { ui.label(format!("Bytes saved to {}", path.display())); }
                Some(Err(e)) => { ui.colored_label(ui.visuals().error_fg_color, format!("Copy failed. {e}")); }
                None => {}
            }
            dialog::actions(ui, |ui| {
                cancel = dialog::primary(ui, "Keep project open", true).clicked();
                discard = dialog::danger(ui, "Close without saving", true).clicked();
            });
        });
        if discard && self.session.managed {
            let stamp = crate::app::document::DocumentStamp::capture(&self.grid, self.project.as_ref());
            self.asks.push(windows::Ask::CloseWithoutSaving(stamp));
        } else if discard {
            self.release_project();
        } else if cancel || modal.should_close() {
            self.session.recovery = None;
        }
        true
    }

    pub(crate) fn use_test_data(&mut self) {
        if self.flush_document() {
            let image = Image::new(synthetic_image(8 << 20, 0x4C54_4544));
            self.replace_document(None, HexGrid::new(image));
            self.source = "test data, 8 MiB, not saved".into();
        }
    }

    /// An image reload resets these forms, whose text is not in the journal.
    /// Check at the point of committing, since another form may have opened
    /// while the user was deciding whether to save, switch or close.
    pub(crate) fn pending_editor_form(&self) -> Option<&'static str> {
        if self.grid.coverage_review.is_some() {
            Some("the checksum coverage review")
        } else if self.tools.checksums.has_pending_changes() {
            Some("the checksum block")
        } else if self.notes.has_pending_changes() {
            Some("the note")
        } else if self.maps.has_pending_form() {
            Some("the map edit")
        } else if self.tools.props.has_pending_changes() {
            Some("the project properties")
        } else {
            None
        }
    }

    pub(crate) fn pending_document_form(&self) -> Option<&'static str> {
        self.pending_editor_form().or_else(|| self.tools.import_wizard.is_some().then_some("the file import"))
    }

    pub(crate) fn work_from_version(&mut self, id: &str) {
        if !self.flush_document() {
            return;
        }
        self.versions.pending_document_form = self.pending_document_form();
        let Some(project) = &mut self.project else { return };
        match self.versions.open_at(project, id) {
            Some(crate::project::versions::Effect::Reload) => self.reload_image(),
            Some(crate::project::versions::Effect::OpenWindow(id)) => {
                self.asks.push(windows::Ask::OpenVersion(project.root().to_owned(), id));
            }
            _ => {}
        }
        if let Some(problem) = self.versions.problem.take() {
            self.grid.note = Some(problem);
        }
    }

    /// Core has already committed a version switch or resize. Keep the
    /// project's lock, the view and cursor, and rebuild all byte-bound state.
    pub(crate) fn reload_image(&mut self) {
        let Some(project) = &self.project else { return };
        let view = self.current_view();
        let versions_open = self.versions.open;
        let pending_details = std::mem::take(&mut self.versions.pending_details);
        let cursor = self.grid.cursor;
        let grid = project_grid(project, self.grid.zoom);
        let disabled = self.maps.deleted_off.clone();
        let editors = std::mem::take(&mut self.versions.open_editors);
        self.collect_map_history();
        self.discard_image_state();
        self.maps.deleted_off = disabled;
        self.versions.open_editors = editors;
        self.grid = grid;
        self.apply_view(&view);
        self.grid.move_cursor(cursor.min(self.grid.image.len().saturating_sub(1)) as i64, false);
        self.tools.checksums.load(self.project.as_ref());
        self.versions.open = versions_open;
        self.versions.pending_details = pending_details;
    }

    /// The view options kept in the project (`view.json`).
    fn current_view(&self) -> le_core::project::ViewSettings {
        use le_core::view::Base;
        let v = &self.grid.view;
        le_core::project::ViewSettings {
            data_mode: v.mode,
            hi_lo: v.hilo(),
            signed: v.signed,
            base: match v.base {
                Base::Binary => "bin",
                Base::Decimal => "dec",
                Base::Hex => "hex",
            }
            .into(),
            factor: v.factor,
            offset: v.offset,
            precision: v.precision,
            unit: v.unit.clone(),
            ignore_factor: v.ignore_factor,
            columns: self.grid.columns as u32,
            right_pane: match self.grid.right {
                grid::RightPane::Ascii => "ascii",
                grid::RightPane::Bars => "bars",
                grid::RightPane::None => "none",
            }
            .into(),
            plot: self.show_plot,
            plot_fit: self.plot.fit,
            map_list: self.maps.show_list,
            ..Default::default()
        }
    }

    fn apply_view(&mut self, s: &le_core::project::ViewSettings) {
        use le_core::view::Base;
        let mut v = self.grid.view.clone();
        v.mode = s.data_mode;
        v.prefer_hilo = if s.data_mode.width() > 1 { s.data_mode.is_hilo() } else { s.hi_lo };
        v.signed = s.signed;
        v.base = match s.base.as_str() {
            "bin" => Base::Binary,
            "dec" => Base::Decimal,
            _ => Base::Hex,
        };
        v.factor = if s.factor.is_finite() && s.factor != 0.0 { s.factor } else { 1.0 };
        v.offset = if s.offset.is_finite() { s.offset } else { 0.0 };
        v.precision = s.precision;
        v.unit = s.unit.clone();
        v.ignore_factor = s.ignore_factor;
        // The saved column count is for the saved width: no rescaling on the way in.
        let rescale = v.rescale_columns;
        v.rescale_columns = false;
        self.grid.set_view(v);
        self.grid.view.rescale_columns = rescale;
        self.grid.set_columns(s.columns as usize);
        self.grid.right = match s.right_pane.as_str() {
            "bars" => grid::RightPane::Bars,
            "none" => grid::RightPane::None,
            _ => grid::RightPane::Ascii,
        };
        self.show_plot = s.plot;
        self.plot.fit = s.plot_fit;
        self.maps.show_list = s.map_list;
    }

    /// A temporary write failure should neither hammer the disk every frame
    /// nor require another layout change to trigger a retry.
    pub(crate) fn autosave_view(&mut self) {
        if let Some(when) = self.session.view_retry_at
            && let Some(delay) = when.checked_duration_since(Instant::now())
        {
            self.ctx.request_repaint_after(delay);
            return;
        }
        self.save_view();
    }

    /// Explicit flushes, including close, always get an immediate attempt.
    pub(crate) fn save_view(&mut self) {
        // Sibling editors may use completely different byte orders and layouts.
        // The first editor supplies the project default. A follower never writes it.
        if self.session.managed
            && self.session.document.as_ref().is_some_and(|d| self.versions.open_editors.iter().any(|o| o.root == d.root && o.id < d.id))
        {
            return;
        }
        // The same between the panes of a split view: the upper one is the project's view.
        if self.split.as_ref().is_some_and(crate::split::SplitView::lower_active) {
            return;
        }
        let now = self.current_view();
        let Some(project) = self.project.as_mut().filter(|p| p.is_writable()) else { return };
        let unchanged = self.session.view_saved.as_ref() == Some(&now) || (self.session.view_saved.is_none() && now == Default::default());
        if !unchanged {
            if let Err(e) = project.set_view_settings(now.clone()) {
                let delay = Duration::from_secs(2);
                self.session.view_retry_at = Some(Instant::now() + delay);
                self.ctx.request_repaint_after(delay);
                self.grid.note = Some(format!("view not saved: {e}"));
                return;
            }
            self.session.view_saved = Some(now);
        }
        if self.session.view_retry_at.take().is_some() {
            self.grid.note.take_if(|note| note.starts_with("view not saved:"));
        }
    }

    /// Create the project the new-project dialog describes, in the projects
    /// folder, and open it.
    #[cfg(test)]
    pub(crate) fn create_project(&mut self, request: crate::project::new::Request) {
        if self.flush_document() && self.reserve_project(&request.folder) {
            self.create_reserved_project(request);
        }
    }

    pub(crate) fn create_reviewed_project(&mut self) {
        if !self.flush_document() {
            return;
        }
        let Some(dialog) = self.tools.new_project.as_ref() else { return };
        let folder = dialog.folder();
        if self.reserve_project(&folder) {
            let request = self.tools.new_project.as_mut().expect("open project form").request(folder);
            self.create_reserved_project(request);
        }
    }

    fn creation_failed(&mut self, problem: String) {
        if let Some(dialog) = &mut self.tools.new_project {
            dialog.creation_problem = Some(problem.clone());
        }
        self.report_problem(problem);
    }

    /// Reserve this exact destination before taking anything from the form.
    /// Cleanup may only remove a new folder created by this attempt.
    fn reserve_project(&mut self, folder: &Path) -> bool {
        if let Err(e) = std::fs::create_dir(folder) {
            self.creation_failed(format!("The project was not created: {e} ({})", folder.display()));
            return false;
        }
        true
    }

    fn create_reserved_project(&mut self, request: crate::project::new::Request) {
        let start = Instant::now();
        let crate::project::new::Request { element, folder, name, bytes, layout, properties, ident: running, outcome, original } = request;
        let rebuild = self.tools.new_project.as_ref().and_then(|dialog| dialog.rebuild.as_ref());
        let registered = rebuild.is_some_and(|plan| plan.registered.is_some());
        let create = || -> Result<Project, String> {
            let rebuild = match rebuild {
                Some(plan) if plan.has_native() => return plan.install(&folder, &name, &properties),
                other => other,
            };
            let mut project =
                Project::create_with_element(&folder, &name, bytes, layout, properties, element).map_err(|e| e.to_string())?;
            if let Some((file, conversion)) = original {
                if let Some(plan) = rebuild {
                    plan.apply(&mut project, &file, conversion)?;
                } else {
                    let version = project.versions().original_version_id.clone();
                    project.keep_converted_file(&version, &file, conversion).map_err(|e| e.to_string())?;
                }
            }
            Ok(project)
        };
        let mut project = match create() {
            Ok(project) => project,
            Err(e) => {
                let leftover = std::fs::remove_dir_all(&folder)
                    .err()
                    .map(|why| format!(" Could not remove the partial project at {} — {why}", folder.display()))
                    .unwrap_or_default();
                if let Some(dialog) = &mut self.tools.new_project {
                    dialog.restore_identification(running, outcome);
                }
                self.creation_failed(format!("The project was not created: {e}.{leftover}"));
                return;
            }
        };
        let answered = outcome.as_ref().filter(|o| !matches!(o, le_services::identify::Outcome::Unavailable { .. }));
        let note = answered.map(|o| match crate::services::ident::apply_reviewed(&mut project, o) {
            Ok(()) => crate::services::ident::describe(o),
            Err(e) => format!("ECU identification not saved: {e}"),
        });
        // A file converter cannot opt the user into an unrelated account service.
        self.install_draft(project, start, None, running, !registered);
        self.look_for_similar_maps();
        if note.is_some() {
            self.identity.note = note;
        }
    }
}

pub(crate) struct Recovery {
    error: String,
    copy: Option<Result<PathBuf, String>>,
}

pub(crate) fn save_recovery(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bin")) {
        return Err("Choose a new file ending in .bin.".into());
    }
    let mut file = std::fs::File::create_new(path).map_err(|e| e.to_string())?;
    file.write_all(bytes).and_then(|_| file.sync_all()).map_err(|e| format!("The file may be incomplete. {e}"))
}
