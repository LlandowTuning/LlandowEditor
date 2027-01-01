use crate::app::start::Choice;
use crate::project::drop_in::{all_ols, is_ols};
use crate::project::zip_open;
use crate::services::converting::{Incoming, NEED_SERVICE, Purpose};
use crate::*;
use le_ui::dialog;

impl EditorWindow {
    /// Keep whether the Overview window is open, and its scale, for next time.
    pub(crate) fn save_overview_settings(&mut self) {
        self.settings.overview_open = self.tools.overview.open;
        self.settings.overview_bytes_per_px = self.tools.overview.bytes_per_px;
        self.settings.save();
    }

    /// Change the hex view's shading switches, here and in every other window, and keep them for next time.
    pub(crate) fn change_shading(&mut self, change: impl FnOnce(&mut crate::grid::HexShading)) {
        change(&mut self.settings.hex_shading);
        self.grid.shading = self.settings.hex_shading;
        self.settings.save();
    }

    /// The projects folder, asking for it the first time it is needed.
    pub(crate) fn projects_root(&mut self) -> Option<std::path::PathBuf> {
        if let Some(root) = &self.settings.projects_root {
            return Some(root.clone());
        }
        let root = rfd::FileDialog::new().set_title("Choose the folder that holds your projects").pick_folder()?;
        self.set_projects_root(root.clone());
        Some(root)
    }

    pub(crate) fn set_projects_root(&mut self, root: std::path::PathBuf) {
        self.settings.projects_root = Some(root.clone());
        self.settings.save();
        if let Some(b) = &mut self.browser {
            let file = crate::app::settings::index_file(&root);
            b.set_root(Some(root), file);
        }
    }

    /// Act on Open, New or test data, asking for files with the system dialogs.
    /// Cancelling a dialog changes nothing.
    pub(crate) fn choose(&mut self, choice: Choice) {
        if self.tools.ols_confirm.is_some()
            && matches!(choice, Choice::NewProject | Choice::ImportOls | Choice::ImportOlsFolder | Choice::NewChips | Choice::ImportProject)
        {
            self.report_drop("Finish the current import first.".into());
            return;
        }
        // A WinOLS import that is running leaves every other command free.
        if matches!(choice, Choice::ImportOls | Choice::ImportOlsFolder) && self.winols_in_the_way() {
            return;
        }
        let target = match choice {
            Choice::Browse => {
                self.open_browser();
                return;
            }
            Choice::ImportOls => {
                if let Some(paths) = rfd::FileDialog::new().set_title("Import WinOLS").add_filter("WinOLS projects", &["ols"]).pick_files()
                {
                    self.import_ols_projects(paths);
                }
                return;
            }
            Choice::ImportOlsFolder => {
                self.choose_winols_folder();
                return;
            }
            Choice::ImportProject => {
                let Some(root) = self.projects_root() else { return };
                let Some(source) =
                    rfd::FileDialog::new().set_title("Copy a native project folder (.ltproj) into the library").pick_folder()
                else {
                    return;
                };
                match le_core::project::import_project(&source, &root) {
                    Ok(copy) => ProjectTarget::Open(copy),
                    Err(e) => {
                        self.report_problem(format!("The project was not imported: {e}"));
                        return;
                    }
                }
            }
            Choice::NewChips => {
                if let Some(root) = self.projects_root() {
                    self.tools.chips = Some(crate::project::chips::Import::new(root));
                }
                return;
            }
            Choice::NewProject => {
                if self.settings.projects_root.is_none() && self.projects_root().is_none() {
                    return;
                }
                let mut extensions = self.plugins.services().ready_converter_extensions(le_services::ServiceKind::FileConvert);
                extensions.extend(
                    [
                        "bin", "ori", "mod", "rom", "img", "hex", "ihex", "s19", "s28", "s37", "srec", "mot", "hexdump", "ols", "csv",
                        "ltdef", "zip", "ltpack",
                    ]
                    .map(str::to_owned),
                );
                extensions.sort();
                extensions.dedup();
                let Some(paths) = rfd::FileDialog::new()
                    .set_title("New project")
                    .add_filter("Project inputs", &extensions)
                    .add_filter("WinOLS projects", &["ols"])
                    .add_filter("All files", &["*"])
                    .pick_files()
                else {
                    return;
                };
                if paths.iter().any(|path| is_ols(path)) {
                    self.import_ols_projects(paths);
                    return;
                }
                let Some(root) = self.projects_root() else {
                    return;
                };
                self.begin_incoming(paths, Purpose::New { root, destination: None, chips: None });
                return;
            }
            Choice::Recent(i) => {
                if let Some(path) = self.settings.recent.get(i).cloned() {
                    self.open_recent(path);
                }
                return;
            }
            Choice::TestData => {
                self.use_test_data();
                return;
            }
            Choice::Sample => {
                let Some(root) = self.projects_root() else { return };
                match crate::project::sample::open_or_create(&root) {
                    Ok(path) => {
                        if let Some(b) = &mut self.browser {
                            b.refresh();
                        }
                        ProjectTarget::Open(path)
                    }
                    Err(e) => {
                        self.report_problem(format!("The sample project could not be made: {e}"));
                        return;
                    }
                }
            }
        };
        self.load_project(target);
    }

    /// Only an explicit, all-OLS selection or drop, or one folder, is offered for an online batch.
    pub(crate) fn import_ols_projects(&mut self, paths: Vec<std::path::PathBuf>) {
        let folder = matches!(paths.as_slice(), [path] if path.is_dir());
        if !folder && !all_ols(&paths) {
            self.report_drop("Choose only WinOLS .ols files to import as separate projects.".into());
            return;
        }
        if self.session.managed {
            self.asks.push(windows::Ask::ImportOls(paths));
            return;
        }
        if self.winols_in_the_way() {
            return;
        }
        if self.tools.deferred.is_some() || self.tools.ols_confirm.is_some() || self.tools.incoming.is_some() {
            self.report_drop("Finish the current import first.".into());
            return;
        }
        let Some(root) = self.projects_root() else { return };
        if folder {
            self.confirm_winols(paths, root);
        } else {
            self.begin_incoming(paths, Purpose::New { root, destination: None, chips: None });
        }
    }

    /// Provider discovery may still be running on the first drop. Keep the
    /// request with this document so it is discarded if the document changes.
    fn defer_file(&mut self, request: DeferredFile) {
        if self.tools.deferred.is_some() {
            self.report_problem("Wait for the previous file to finish opening.".into());
        } else {
            self.tools.deferred = Some(request);
        }
    }

    pub(crate) fn resume_deferred(&mut self) {
        if self.plugins.is_checking() {
            return;
        }
        if std::mem::take(&mut self.identity.wait_for_plugins) {
            self.identify_on_open();
        }
        match self.tools.deferred.take() {
            Some(DeferredFile::Drop(path)) => self.drop_file(path),
            Some(DeferredFile::New(path)) => self.new_project_from(path),
            Some(DeferredFile::Import(path)) => self.start_import(path),
            Some(DeferredFile::Inputs(paths, purpose)) => self.begin_reviewed_incoming(paths, purpose),
            Some(DeferredFile::Ols(paths, purpose)) => self.begin_incoming(paths, purpose),
            None => {}
        }
    }

    /// Indirect requests, including command-line paths, always require review.
    pub(crate) fn request_creation(&mut self, bin: std::path::PathBuf, destination: Option<std::path::PathBuf>) {
        let Some(root) = destination.as_ref().and_then(|d| d.parent().map(|p| p.to_path_buf())).or_else(|| self.projects_root()) else {
            return;
        };
        if destination.as_ref().is_some_and(|d| d.exists()) {
            self.report_problem("Choose an unused destination for the new project.".into());
            return;
        }
        self.begin_reviewed_incoming(vec![bin], Purpose::New { root, destination, chips: None });
    }

    pub(crate) fn new_project_from(&mut self, bin: std::path::PathBuf) {
        if self.session.managed {
            self.asks.push(windows::Ask::NewProjectFrom(bin));
        } else if is_plugin_package(&bin) {
            self.plugins.review_package(&bin);
        } else if self.plugins.is_checking() {
            self.defer_file(DeferredFile::New(bin));
        } else {
            self.request_creation(bin, None);
        }
    }

    /// A verified extraction is already the service result. Never submit it again as an import.
    pub(crate) fn new_from_extraction(&mut self, path: std::path::PathBuf, bytes: Vec<u8>) {
        if self.session.managed {
            self.asks.push(windows::Ask::Extracted(path, bytes));
            return;
        }
        if self.tools.ols_confirm.is_some() || self.tools.incoming.is_some() || self.tools.new_project.is_some() {
            self.report_problem("Finish the current project first.".into());
            return;
        }
        let Some(root) = self.projects_root() else {
            return;
        };
        self.tools.new_project =
            Some(crate::project::new::NewProjectDialog::from_file(path, bytes, root, self.services(), self.online(), &self.ctx));
    }

    pub(crate) fn import_browser(&mut self) -> &mut browser::Browser {
        if self.workspace.enabled {
            self.workspace.page = crate::workspace::Page::Projects;
        }
        if self.browser.is_none() || !self.screen.browsing() {
            self.open_browser();
        }
        self.browser.as_mut().expect("project browser opened")
    }

    /// A screen of an import is open. A WinOLS import that is running is not
    /// one: it goes on beside whatever else is done.
    pub(crate) fn import_busy(&self) -> bool {
        self.tools.ols_confirm.is_some()
            || self.tools.incoming.is_some()
            || self.tools.import_wizard.is_some()
            || self.tools.new_project.is_some()
    }

    pub(crate) fn begin_incoming(&mut self, paths: Vec<std::path::PathBuf>, purpose: Purpose) {
        let Purpose::New { root, destination: None, chips: None } = &purpose else {
            return self.begin_reviewed_incoming(paths, purpose);
        };
        if !all_ols(&paths) {
            return self.begin_reviewed_incoming(paths, purpose);
        }
        if self.import_busy() {
            self.report_drop("Finish the current import first.".into());
            return;
        }
        if self.plugins.is_checking() {
            self.defer_file(DeferredFile::Ols(paths, purpose));
            return;
        }
        self.confirm_winols(paths, root.clone());
    }

    pub(crate) fn begin_reviewed_incoming(&mut self, paths: Vec<std::path::PathBuf>, purpose: Purpose) {
        if self.import_busy() {
            self.report_drop("Finish the current import first.".into());
            return;
        }
        if self.plugins.is_checking() {
            self.defer_file(DeferredFile::Inputs(paths, purpose));
            return;
        }
        if let [path] = &paths[..]
            && zip_open::is_zip(path)
        {
            return self.open_zip(path.clone());
        }
        if let [path] = &paths[..]
            && crate::project::ltpack::is_pack(path)
        {
            return self.open_pack(path.clone());
        }
        let services = self.services().filter(|_| self.online());
        match Incoming::files(paths, purpose, self.project.as_ref()).and_then(|mut incoming| {
            incoming.discover(self.plugins.services(), services, &self.ctx)?;
            Ok(incoming)
        }) {
            Ok(review) => self.tools.incoming = Some(review),
            Err(e) => self.report_drop(e),
        }
    }

    pub(crate) fn drive_incoming(&mut self, ctx: &egui::Context) {
        self.drive_winols_import(ctx);
        if self.drive_winols_confirm(ctx) {
            return;
        }
        let Some(mut incoming) = self.tools.incoming.take() else {
            return;
        };
        let services = self.services().filter(|_| self.online());
        match incoming.show(ctx, services, self.project.as_ref(), self.plugins.services()) {
            Ok(false) => self.tools.incoming = Some(incoming),
            Ok(true) => {
                if let Err(e) = incoming.accept(self) {
                    self.report_drop(e);
                }
            }
            Err(e) if !e.is_empty() => self.report_drop(e),
            Err(_) => {}
        }
    }

    /// Open the import wizard for an ECU file going into the open project.
    pub(crate) fn start_import(&mut self, path: std::path::PathBuf) {
        if is_plugin_package(&path) {
            self.plugins.review_package(&path);
            return;
        }
        if self.plugins.is_checking() {
            self.defer_file(DeferredFile::Import(path));
            return;
        }
        if !is_ols(&path)
            && crate::project::drop_in::read_head(&path).is_some_and(|head| crate::services::hosted_import::is_native(&path, &head))
        {
            self.import_dropped_maps(&path);
            return;
        }
        if self.project.is_none() {
            self.new_project_from(path);
            return;
        }
        if self.tools.import_wizard.is_some() {
            self.report_problem("Finish the import that is open first.".into());
            return;
        }
        let p = self.project.as_ref().expect("open project");
        let purpose = Purpose::Version {
            root: p.root().into(),
            project: p.manifest().project_id.clone(),
            parent: p.versions().working_base_version_id.clone(),
        };
        self.begin_reviewed_incoming(vec![path], purpose);
    }

    pub(crate) fn show_import_wizard(&mut self, ctx: &egui::Context) {
        if self.tools.import_wizard.as_ref().is_some_and(|w| {
            w.conversion.is_some() && !w.registered.as_ref().map_or_else(|| self.online(), |route| route.available(self.plugins.services()))
        }) {
            self.tools.import_wizard = None;
            self.report_drop(NEED_SERVICE.into());
            return;
        }
        let pending = self.pending_editor_form().or_else(|| self.versions.has_pending_form().then_some("the version details"));
        let (Some(wizard), Some(project)) = (self.tools.import_wizard.as_mut(), self.project.as_mut()) else {
            self.tools.import_wizard = None;
            return;
        };
        let Some(outcome) = wizard.show(ctx, project, pending) else { return };
        let registered = wizard.registered.is_some();
        let converted = wizard.conversion.take().zip(wizard.original_input.take()).map(|(c, bytes)| (wizard.path.clone(), c, bytes));
        self.tools.import_wizard = None;
        let mut kept_problem = None;
        let id = match outcome {
            crate::project::drop_in::Outcome::Cancelled => return,
            crate::project::drop_in::Outcome::OpenExisting(id) => id,
            crate::project::drop_in::Outcome::Imported(saved) => {
                let id = saved.id;
                if let Some((file, conversion, bytes)) = converted
                    && let Err(e) = project.keep_converted_bytes(&id, &file, conversion, &bytes)
                {
                    kept_problem = Some(format!("The version was imported, but the original file was not kept with it: {e}"));
                }
                if !registered {
                    crate::services::ident::queue_version(&mut self.application.queue_mut(), project, &id);
                }
                if saved.resized {
                    self.reload_image();
                }
                if let Some(details) = saved.pending {
                    self.versions.pending_details.push(details);
                    self.versions.open = true;
                }
                id
            }
            crate::project::drop_in::Outcome::Resized(problem) => {
                // The project changed size on disk: everything is read again.
                self.reload_image();
                self.versions.show_problem(format!("The project was made larger, but the file was not imported: {problem}"));
                return;
            }
        };
        // Stay on the version being worked on, and show the imported file
        // beside it in the compare workspace, with its differences marked.
        self.compare_with_version(&id);
        if let Some(mut text) = kept_problem {
            if let Some(other) = self.versions.problem.take() {
                text.push_str(&format!("\n{other}"));
            }
            self.versions.show_problem(text);
        }
    }

    /// Open the compare workspace with this project's version `id` as side B,
    /// beside the working copy.
    pub(crate) fn compare_with_version(&mut self, id: &str) {
        let Some(project) = self.project.as_ref() else { return };
        let name = project.version(id).map(|v| v.name.clone()).unwrap_or_default();
        match crate::compare::side::CompareSide::this_version(project, id) {
            Ok(side) => {
                let len = self.grid.image.len();
                if let Some(crate::compare::side::Effect::Open) = self.compare.set_side_b(side, len) {
                    self.open_workspace();
                }
                self.versions.select(id);
                self.grid.note = Some(format!("Imported as version \"{name}\", shown beside your working copy"));
            }
            Err(e) => self.versions.show_problem(e.to_string()),
        }
    }

    /// Move a project to Deleted projects, from the project list. The open
    /// project is closed first, so its lock does not keep it in place.
    pub(crate) fn delete_project(&mut self, path: std::path::PathBuf) {
        let Some(root) = self.settings.projects_root.clone() else { return };
        if self.project.as_ref().is_some_and(|p| crate::app::session::same_path(p.root(), &path)) {
            self.close_project();
            if self.project.is_some() {
                return;
            }
            self.open_browser();
        }
        let result = le_core::project::delete_project(&path, &root);
        if let Some(b) = &mut self.browser {
            match result {
                Ok(moved) => b.project_deleted(&path, &moved),
                Err(e) => b.problem = Some(format!("The project was not deleted: {e}")),
            }
        }
    }

    /// Save properties edited in the project list, through the open project
    /// when it is this one, otherwise by opening it briefly as the writer.
    pub(crate) fn save_properties(&mut self, path: &std::path::Path, values: &std::collections::BTreeMap<String, String>) {
        let result = match self.project.as_mut().filter(|p| p.root() == path) {
            Some(p) => p.set_properties(values).map_err(|e| e.to_string()),
            None => match Project::open(path) {
                Ok(mut p) if p.is_writable() => p.set_properties(values).map_err(|e| e.to_string()),
                Ok(p) => Err(p.report().read_only.as_ref().map_or_else(|| "it is open read-only".to_string(), ToString::to_string)),
                Err(e) => Err(e.to_string()),
            },
        };
        if let Some(b) = &mut self.browser {
            match result {
                Ok(()) => {
                    b.problem = None;
                    b.project_changed(path);
                }
                Err(e) => b.problem = Some(format!("The properties were not saved: {e}")),
            }
        }
    }

    /// Files dropped on the window go where their kind belongs; files
    /// dragged over it get a message saying what the drop will do.
    pub(crate) fn take_drops(&mut self, ui: &mut egui::Ui) {
        let hovered: Vec<std::path::PathBuf> = ui.input(|i| i.raw.hovered_files.iter().filter_map(|f| f.path.clone()).collect());
        let hovering = ui.input(|i| !i.raw.hovered_files.is_empty());
        if hovering {
            let rect = ui.ctx().content_rect();
            let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop-hint")));
            painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(110));
            let text = crate::project::drop_in::hover_text(&hovered, self.project.is_some());
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(22.0), egui::Color32::WHITE);
        }
        let dropped: Vec<std::path::PathBuf> =
            ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if dropped.len() > 1 {
            if all_ols(&dropped) {
                self.import_ols_projects(dropped);
            } else {
                self.report_drop("Drop only WinOLS projects together, or drop one file at a time.".into());
            }
            return;
        }
        let Some(path) = dropped.into_iter().next() else { return };
        self.drop_file(path);
    }

    pub(crate) fn drop_file(&mut self, path: std::path::PathBuf) {
        if is_plugin_package(&path) {
            self.plugins.review_package(&path);
            return;
        }
        if is_ols(&path) || crate::project::winols::is_winols_folder(&path) {
            self.import_ols_projects(vec![path]);
            return;
        }
        if zip_open::is_zip(&path) {
            return self.open_zip(path);
        }
        if crate::project::ltpack::is_pack(&path) {
            return self.open_pack(path);
        }
        if self.plugins.is_checking() {
            self.defer_file(DeferredFile::Drop(path));
            return;
        }
        let kind = crate::project::drop_in::classify(&path);
        // Allow a converter's own suffix even if the input would look like an
        // unnamed binary. Recognised image, project and log routes keep priority.
        use crate::project::drop_in::Kind;
        if matches!(kind, Kind::Unknown(_) | Kind::Image(le_core::formats::FileFormat::Binary))
            && let Some(ext) = path.extension().and_then(|s| s.to_str())
            && !crate::project::formats_io::EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
            && self
                .plugins
                .services()
                .ready_converter_extensions(le_services::ServiceKind::MapConvert)
                .iter()
                .any(|e| e.eq_ignore_ascii_case(ext))
        {
            self.import_dropped_maps(&path);
            return;
        }
        match kind {
            crate::project::drop_in::Kind::Image(_) => self.start_import(path),
            crate::project::drop_in::Kind::Csv => self.tools.csv_drop = Some(path),
            crate::project::drop_in::Kind::Log => self.open_recording(path),
            crate::project::drop_in::Kind::Maps | crate::project::drop_in::Kind::Hosted(_) => {
                if self.project.is_none() {
                    self.report_drop("Maps live in projects: open or make a project first, then drop the map list on it.".into());
                    return;
                }
                self.import_dropped_maps(&path);
            }
            crate::project::drop_in::Kind::Project => {
                self.load_project(ProjectTarget::Open(path));
            }
            crate::project::drop_in::Kind::PluginPackage => self.plugins.review_package(&path),
            crate::project::drop_in::Kind::Unknown(why) => {
                let text = format!(
                    "{why}. Drop an ECU file (bin, Intel HEX, S-record), a map list (LlandowEditor definition, WinOLS CSV, KP, A2L, XDF) or a project folder."
                );
                if path.is_file()
                    && (path.extension().is_some_and(|e| e.eq_ignore_ascii_case("hexdump"))
                        || !self.plugins.services().file_converters().is_empty())
                {
                    self.start_import(path);
                    return;
                }
                self.report_drop(text);
            }
        }
    }

    pub(crate) fn import_dropped_maps(&mut self, path: &std::path::Path) {
        self.maps.map_registry = self.plugins.services().clone();
        self.maps.import_file(path, self.project.as_ref(), self.online());
        self.maps.show_list = true;
    }

    /// No converter, service or plugin receives the file while the user decides.
    pub(crate) fn choose_csv(&mut self, ctx: &egui::Context) {
        let Some(path) = self.tools.csv_drop.take() else { return };
        let mut log = false;
        let mut maps = false;
        let mut cancel = false;
        let modal = dialog::modal(ctx, egui::Id::unique(("csv-drop", ctx.viewport_id()))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 64.0).clamp(240.0, 420.0));
            ui.heading("How should this CSV open?");
            ui.label(path.file_name().unwrap_or_default().to_string_lossy());
            ui.add_space(6.0);
            log = kit::command(ui, chrome::icon::CHART, "Open log locally", false, true).clicked();
            ui.weak("View locally or add the recording to the selected project and choose the tested binary.");
            ui.add_space(6.0);
            let editable = self.screen == Screen::Editor && self.project.as_ref().is_some_and(|p| p.is_writable());
            maps = kit::command(ui, chrome::icon::IMPORT, "Import as a map list…", false, editable)
                .on_disabled_hover_text("Open a writable project to import maps.")
                .clicked();
            ui.weak("Definition conversion may send this file to the online service after confirmation.");
            dialog::actions(ui, |ui| {
                cancel = dialog::secondary(ui, "Cancel", true).clicked();
            });
        });
        if log {
            self.open_recording(path);
        } else if maps {
            self.import_dropped_maps(&path);
        } else if !cancel && !modal.should_close() {
            self.tools.csv_drop = Some(path);
        }
    }

    pub(crate) fn report_drop(&mut self, text: String) {
        if self.project.is_some() && self.screen == Screen::Editor {
            self.versions.show_problem(text);
        } else {
            self.report_problem(text);
        }
    }

    /// Side B was chosen: the windows show the two sides in the compare window.
    pub(crate) fn open_workspace(&mut self) {
        if !self.pass_edits_to_project() {
            return;
        }
        self.versions.comparing = self.compare.this_project_version().map(str::to_string);
        self.asks.push(windows::Ask::CompareSide);
    }

    /// Measure differences against the Original again, keeping the edits and
    /// undo history. Side B goes; side A keeps its reference choice.
    pub(crate) fn stop_comparing(&mut self) {
        self.compare.stop();
        self.versions.comparing = None;
        if let Some(original) = self.project.as_ref().and_then(|p| p.original(p.active_index())) {
            self.grid.show_original_baseline(original);
        }
    }

    pub(crate) fn pass_edits_to_project(&mut self) -> bool {
        if let Err(e) = self.grid.submit_edits(self.project.as_mut(), &mut self.maps) {
            self.grid.editing = false;
            self.project_problem = Some(format!("not saved: {e}"));
            return false;
        }
        if let Some(e) = self.project.as_ref().and_then(|p| p.journal_failure()) {
            self.grid.editing = false;
            self.project_problem = Some(format!("edits are no longer being saved: {e}"));
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests;
