use crate::*;

/// Native clipboard reads return as an input event in the next frame.
/// A cancelled target still consumes that event so it cannot reach another image.
pub(crate) struct PasteRequest {
    frame: u64,
    pub(crate) at: Option<usize>,
}

impl EditorWindow {
    /// Consume only the requested paste, before text fields and map windows
    /// can interpret it. Ordinary keyboard paste still follows keyboard focus.
    pub(crate) fn receive_paste(&mut self, ctx: &egui::Context, covered: bool) {
        let Some(request) = &self.session.paste else { return };
        // egui may run several layout passes before sending the command.
        if request.frame == ctx.cumulative_frame_nr() {
            return;
        }
        let at = request.at;
        self.session.paste = None;
        let text = ctx.input_mut(|i| {
            let index = i.events.iter().position(|e| matches!(e, egui::Event::Paste(_)))?;
            let egui::Event::Paste(text) = i.events.remove(index) else { unreachable!() };
            Some(text)
        });
        let Some(at) = at else { return };
        if covered || self.screen != Screen::Editor || !chrome::Availability::of(self).allows(&chrome::Cmd::Paste) {
            return;
        }
        if let Some(text) = text {
            self.grid.paste_from_clipboard(ctx, text, at);
        } else {
            self.grid.note = Some("No text to paste from the clipboard.".into());
        }
    }

    /// What the title bar and ribbon show, read fresh each frame.
    pub(crate) fn chrome_state(&self, editor: bool) -> chrome::State {
        let title = match &self.project {
            Some(p) if editor => {
                use le_core::index::keys;
                let manifest = p.manifest();
                let mut title = manifest.name.clone();
                if let Some(v) = p.version(&p.versions().working_base_version_id) {
                    title.push_str(&format!("  ·  {}", v.name));
                    if v.version_id == p.versions().original_version_id && v.name != "Original" {
                        title.push_str(" [Original]");
                    }
                    if self.session.document.as_ref().map_or_else(|| p.has_draft_changes(&v.version_id), |d| d.dirty) {
                        title.push_str(" *");
                    }
                }
                for (key, label) in [(keys::LICENCE_PLATE, "Reg"), (keys::VIN, "VIN")] {
                    if let Some(value) = manifest.properties.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()) {
                        title.push_str(&format!("  ·  {label} {value}"));
                    }
                }
                format!("{title}  —  LlandowEditor")
            }
            Some(p) => format!("{}  —  LlandowEditor", p.manifest().name),
            None if editor => {
                self.standalone_title().map_or_else(|| "LlandowEditor".to_owned(), |name| format!("{name}  —  LlandowEditor"))
            }
            None => "LlandowEditor".to_string(),
        };
        let mut notes = Vec::new();
        if let Some(why) = self.project.as_ref().and_then(|p| p.report().read_only.clone()) {
            notes.push((format!("read-only: {why}"), true));
        }
        let status = self.project.as_ref().and_then(|project| {
            let queue = self.application.queue();
            match self.identification_means() {
                crate::services::ident::Means::Online => crate::services::ident::Status::waiting(project, &queue, self.online()),
                blocked @ crate::services::ident::Means::Blocked(_) => {
                    Some(crate::services::ident::Status::of_with(project, &queue, false, &blocked))
                }
                _ => None,
            }
        });
        if let Some(status) = status.filter(crate::services::ident::Status::is_waiting) {
            notes.push((status.label(), false));
        } else if let Some(note) = &self.identity.note {
            notes.push((note.clone(), false));
        }
        if editor {
            notes.push((format!("{} bytes", self.grid.image.len()), false));
        }
        let bpr = self.grid.bytes_per_row();
        chrome::State {
            title,
            editor,
            managed: self.session.managed,
            can_sync: self.session.can_sync,
            sync_position: self.session.sync_position,
            sync_offset: self.session.sync_offset,
            availability: chrome::Availability::of(self),
            undo: self.grid.changes.can_undo().then(|| self.grid.changes.undo_label().unwrap_or_default().to_string()),
            redo: self.grid.changes.can_redo().then(|| self.grid.changes.redo_label().unwrap_or_default().to_string()),
            view: self.grid.view.clone(),
            right: self.grid.right,
            bars_fit: self.grid.bars_dynamic,
            shading: self.settings.hex_shading,
            row_filter: self.grid.row_filter_active(),
            steps_original_only: self.settings.diff_steps_original_only,
            reference_paused: self.grid.image.reference_paused(),
            show_plot: self.show_plot,
            plot_fit: self.plot.fit,
            split: self.split.is_some(),
            map_list: self.maps.show_list,
            item_summary: self.maps.summary_open,
            patches: self.maps.patches_open,
            map_manager: self.maps.manager_open,
            overview: self.tools.overview.open,
            data_inspector: self.settings.data_inspector_open,
            history: self.tools.history.open,
            selection: self.grid.sel.mode,
            columns: self.grid.columns,
            origin: (!self.grid.origin.is_multiple_of(bpr)).then_some(self.grid.origin),
            notes,
            zoom: self.grid.zoom,
            plot_all: self.plot.shows_all(&self.grid),
            versions: self.project.as_ref().filter(|_| editor && self.shell.chrome.tab == chrome::Tab::Project).map_or_else(
                Vec::new,
                |p| {
                    let v = p.versions();
                    let compared = self.compare.this_project_version();
                    v.versions
                        .iter()
                        .map(|x| chrome::VersionRow {
                            id: x.version_id.clone(),
                            name: x.name.clone(),
                            created: x.created_at.clone(),
                            notes: x.notes.clone(),
                            original: x.version_id == v.original_version_id,
                            base: x.version_id == v.working_base_version_id,
                            compared: compared == Some(x.version_id.as_str()),
                        })
                        .collect()
                },
            ),
            gallery: chrome::Gallery {
                has_tools: editor && self.plugins.has_tools(),
                items: if editor && self.shell.chrome.tab == chrome::Tab::Plugins {
                    self.plugins.installed(self.application.account().as_deref())
                } else {
                    Vec::new()
                },
                tools: if editor && self.shell.chrome.tab == chrome::Tab::PluginTools { self.plugins.tools() } else { Vec::new() },
            },
            online_services: self.application.account().map(|a| a.name().to_string()),
        }
    }

    pub(crate) fn run(&mut self, ctx: &egui::Context, cmd: chrome::Cmd) {
        use chrome::Cmd;
        // Re-check at dispatch. Two commands from one frame can have different
        // targets if the first one closed a project or changed the selection.
        let available = chrome::Availability::of(self);
        if !available.allows(&cmd) {
            match cmd {
                Cmd::Paste => self.grid.note = Some("Cannot paste into a read-only project.".into()),
                Cmd::EditBytes if !self.grid.view.is_plain_hex8() => {
                    self.grid.note = Some("Typing over bytes needs 8-bit hex with no factor.".into());
                }
                _ => {}
            }
            return;
        }
        match cmd {
            Cmd::SyncPosition => self.session.sync_position = !self.session.sync_position,
            Cmd::SyncOffset(offset) => self.session.sync_offset = offset,
            Cmd::NewWindow if self.session.managed => self.asks.push(windows::Ask::Workspace(crate::workspace::Page::OpenProjects)),
            Cmd::Projects if self.session.managed => self.asks.push(windows::Ask::Workspace(crate::workspace::Page::Projects)),
            Cmd::Colours if self.session.managed => self.asks.push(windows::Ask::Colours),
            Cmd::Backup if self.session.managed => self.asks.push(windows::Ask::Backup),
            Cmd::Preferences if self.session.managed => self.asks.push(windows::Ask::Workspace(crate::workspace::Page::Settings)),
            Cmd::Plugins if self.session.managed => self.asks.push(windows::Ask::Workspace(crate::workspace::Page::Plugins)),
            Cmd::NewProject | Cmd::NewChips | Cmd::ImportProject if self.session.managed => {
                self.asks.push(windows::Ask::Create(match cmd {
                    Cmd::NewChips => crate::app::start::Choice::NewChips,
                    Cmd::ImportProject => crate::app::start::Choice::ImportProject,
                    _ => crate::app::start::Choice::NewProject,
                }));
            }
            Cmd::Projects => self.choose(crate::app::start::Choice::Browse),
            Cmd::NewProject => self.choose(crate::app::start::Choice::NewProject),
            Cmd::NewChips => self.choose(crate::app::start::Choice::NewChips),
            Cmd::ImportProject => self.choose(crate::app::start::Choice::ImportProject),
            Cmd::ImportFile => {
                if let Some(path) = crate::project::versions::pick_import_file(self.plugins.services()) {
                    self.start_import(path);
                }
            }
            Cmd::CloseProject => self.close_project(),
            Cmd::NewWindow => self.asks.push(windows::Ask::NewWindow(None)),
            Cmd::IdentifyLocally => self.start_local_identification(true),
            Cmd::ProjectProperties => {
                if let Some(p) = &self.project {
                    self.tools.props.start(p);
                }
            }
            Cmd::Help => self.shell.help.open(ctx),
            Cmd::Shortcuts => self.shell.shortcuts_open = true,
            Cmd::WhatsNew => self.shell.whats_new.open(),
            Cmd::Outgoing => self.shell.outgoing.open(),
            Cmd::About(page) => self.shell.about.open_at(page),
            Cmd::Feedback(kind) => self.shell.feedback.open(kind),
            #[cfg(feature = "dev-tools")]
            Cmd::TestCrash => panic!("a test crash, asked for from the command palette"),
            Cmd::Plugins => self.plugins.toggle(),
            Cmd::Agent => self.tools.agent.open = true,
            Cmd::ShowPlugin(key) => self.plugins.open_item(key),
            Cmd::PluginTool(key) if self.screen == Screen::Editor => self.plugins.invoke_tool(ctx, &self.grid, self.project.as_ref(), &key),
            Cmd::PluginTool(_) => {}
            Cmd::InstallPlugin => self.plugins.choose_package(),
            Cmd::RescanPlugins => {
                self.plugins.rescan();
                self.plugins.open = true;
            }
            Cmd::ScanSettings => {
                self.plugins.want_structural_scan(ctx, &self.grid, self.project.as_ref());
                ctx.request_repaint();
            }
            Cmd::DetectMaps => {
                self.maps.manager_open = false;
                self.plugins.want_detect(ctx, &self.grid, self.project.as_ref());
                ctx.request_repaint();
            }
            Cmd::Colours => self.shell.prefs.open_at(prefs_ui::Page::Colours),
            Cmd::Backup => self.shell.prefs.open_at(prefs_ui::Page::Backup),
            Cmd::Preferences => self.shell.prefs.open = true,
            Cmd::Palette => self.shell.palette.open(),
            Cmd::OpenRecent(path) => self.open_recent(path),
            Cmd::SaveVersion => {
                if !self.pass_edits_to_project() {
                    return;
                }
                self.versions.start_save(self.project.as_ref());
            }
            Cmd::Versions => {
                if !self.pass_edits_to_project() {
                    return;
                }
                self.versions.open = true;
            }
            Cmd::CompareWith => {
                let root = self.settings.projects_root.clone();
                let file = root.as_deref().and_then(crate::app::settings::index_file);
                self.compare.open(root, file);
            }
            Cmd::CompareSeveral => {
                if !self.pass_edits_to_project() {
                    return;
                }
                self.open_compare_many();
            }
            Cmd::OpenVersionWindow(id) => {
                if let Some(p) = &self.project {
                    self.asks.push(windows::Ask::OpenVersion(p.root().to_owned(), id));
                }
            }
            Cmd::WorkFromVersion(id) => self.work_from_version(&id),
            Cmd::CompareVersion(id) => {
                if !self.pass_edits_to_project() {
                    return;
                }
                if let Some(p) = self.project.as_ref() {
                    match crate::compare::side::CompareSide::this_version(p, &id) {
                        Ok(side) => {
                            let len = self.grid.image.len();
                            if let Some(crate::compare::side::Effect::Open) = self.compare.set_side_b(side, len) {
                                self.open_workspace();
                            }
                        }
                        Err(e) => self.grid.note = Some(format!("could not compare with that version: {e}")),
                    }
                }
            }
            Cmd::StopComparing => {
                self.stop_comparing();
                self.asks.push(windows::Ask::Link(crate::compare::link::Cmd::Unlink));
            }
            Cmd::CompareMaps => self.asks.push(windows::Ask::Link(crate::compare::link::Cmd::Maps)),
            Cmd::CompareWindow => self.asks.push(windows::Ask::Link(crate::compare::link::Cmd::CompareWindow)),
            Cmd::ExportFile => self.export_file(),
            Cmd::SaveAsOneFile => self.save_open_project_as_one_file(),
            Cmd::Checksums => self.tools.checksums.open = !self.tools.checksums.open,
            Cmd::SavedDtcTable => self.plugins.view_saved_table(&self.grid, self.project.as_ref()),
            Cmd::DtcTables => self.tools.online.dtc.open = !self.tools.online.dtc.open,
            Cmd::OpenContainer => self.tools.online.containers.open = true,
            Cmd::OpenFolder => {
                if let Some(p) = &self.project {
                    // The system's file manager: Explorer, Finder, or whatever xdg-open picks.
                    #[cfg(windows)]
                    let opener = "explorer";
                    #[cfg(target_os = "macos")]
                    let opener = "open";
                    #[cfg(all(unix, not(target_os = "macos")))]
                    let opener = "xdg-open";
                    let _ = std::process::Command::new(opener).arg(p.root()).spawn();
                }
            }
            Cmd::Exit if self.session.managed => self.asks.push(windows::Ask::Exit),
            Cmd::Exit => ctx.send_viewport_cmd(ViewportCommand::Close),
            Cmd::Undo => self.grid.undo(),
            Cmd::Redo => self.grid.redo(),
            Cmd::Copy => self.grid.copy_to_clipboard(ctx, clip::ClipFormat::Tsv),
            Cmd::Paste => {
                ctx.memory_mut(|m| m.stop_text_input());
                self.session.paste = Some(PasteRequest { frame: ctx.cumulative_frame_nr(), at: Some(self.grid.cursor) });
                ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
                ctx.request_repaint();
            }
            Cmd::Change => self.tools.change.open(grid::ChangeTab::Set, &self.grid),
            Cmd::EditBytes => self.grid.editing = true,
            Cmd::GoTo => {
                self.tools.goto_open = true;
                self.tools.goto_text.clear();
                self.tools.goto_error = None;
            }
            Cmd::Find => self.tools.find.open(),
            Cmd::TextStrings => self.tools.strings.open = !self.tools.strings.open,
            Cmd::FindSelection => self.grid.request = Some(grid::Request::FindSelection),
            Cmd::DiffList => self.tools.diff_list.toggle(),
            Cmd::DiffRows => self.grid.show_difference_rows(),
            Cmd::AllRows => self.grid.set_row_filter(None),
            Cmd::Diff(step) => self.grid.step_difference(step),
            Cmd::StepsOriginalOnly(on) => self.set_steps_original_only(on),
            Cmd::PauseReference(paused) => self.grid.ask_reference_pause(paused),
            Cmd::Width(..)
            | Cmd::HiLo(_)
            | Cmd::Signed
            | Cmd::Base(_)
            | Cmd::Show(_)
            | Cmd::ZoomIn
            | Cmd::ZoomOut
            | Cmd::ZoomReset
            | Cmd::Columns(_)
            | Cmd::RightPane(_)
            | Cmd::PlotZoomIn
            | Cmd::PlotZoomOut
            | Cmd::PlotWhole => chrome::hex_view::apply(&cmd, &mut self.grid, &mut self.plot),
            Cmd::ViewProperties => self.tools.view_props = true,
            Cmd::ResetOrigin => self.grid.set_origin(0),
            Cmd::BarsFit => self.grid.bars_dynamic = !self.grid.bars_dynamic,
            Cmd::FadeCode => self.change_shading(|s| s.fade_code = !s.fade_code),
            Cmd::ShadeValues => self.change_shading(|s| s.shade_values = !s.shade_values),
            Cmd::ChecksumCoverage => {
                self.change_shading(|s| s.checksum_coverage = !s.checksum_coverage);
                self.tools.checksums.refresh(&mut self.grid, self.project.as_ref(), self.plugins.providers());
                if self.grid.shading.checksum_coverage && self.grid.coverage.is_empty() {
                    self.grid.note = Some(if self.project.is_some() {
                        "no checksum blocks to show here: add them in Checksums".into()
                    } else {
                        "checksum blocks are kept in a project, so there is no coverage to show for this file".into()
                    });
                }
            }
            Cmd::Plot => self.show_plot = !self.show_plot,
            Cmd::PlotFit => self.plot.fit = !self.plot.fit,
            Cmd::SplitView => {
                // Closing keeps the active pane's view: it is the grid's own.
                self.split = match self.split.take() {
                    Some(_) => None,
                    None => Some(crate::split::SplitView::open(&self.grid, &self.plot)),
                };
            }
            Cmd::OtherPane => match &mut self.split {
                Some(split) => {
                    if !split.switch(&mut self.grid, &mut self.plot) {
                        self.grid.note = Some("finish what the mouse is doing in this pane first".into());
                    }
                }
                None => self.grid.note = Some("there is one pane: Split view shows the file twice".into()),
            },
            Cmd::MapList => self.maps.show_list = !self.maps.show_list,
            Cmd::ItemSummary => self.maps.summary_open = !self.maps.summary_open,
            Cmd::Patches => self.maps.patches_open = !self.maps.patches_open,
            Cmd::MapManager => self.maps.manager_open = !self.maps.manager_open,
            Cmd::Analyser => self.maps.open_analyser(None, None),
            Cmd::OpenLog => self.show_recordings(),
            Cmd::ChangeReport => self.tools.report.open = true,
            Cmd::PrintHex => self.tools.hex_print.open = true,
            Cmd::MemoryExplorer => self.tools.memories.open = true,
            Cmd::ProjectToolbar => self.tools.toolbar.configure(),
            Cmd::Preflight => self.open_preflight(ctx),
            Cmd::MirrorReview => {
                if let Some(p) = &self.project {
                    self.tools.memories.open_mirrors(p, &self.grid);
                }
            }
            Cmd::Sessions => self.asks.push(windows::Ask::Sessions),
            Cmd::DataInspector => self.toggle_data_inspector(),
            Cmd::Overview => {
                self.tools.overview.open = !self.tools.overview.open;
                self.save_overview_settings();
            }
            Cmd::History => self.keep_history_open(!self.tools.history.open),
            Cmd::DefineMap => self.maps.define_from(&self.grid, self.project.as_ref()),
            Cmd::PreviewSelection => self.maps.preview_selection(&self.grid),
            Cmd::ImportMapList => {
                if let Some(path) = crate::services::hosted_import::pick(self.plugins.services()) {
                    self.import_dropped_maps(&path);
                }
            }
            Cmd::SimilarProjectMaps => self.open_similar_maps(),
            Cmd::FileDefinitions => self.open_definitions(),
            Cmd::SelectionMode(m) => {
                while self.grid.sel.mode != m {
                    self.grid.cycle_selection_mode();
                }
            }
            Cmd::SelectChanges => self.grid.select_changes(false),
            Cmd::ClearSelection => self.grid.clear_selection(),
            Cmd::SaveSelection => self.grid.request = Some(grid::Request::SaveSelection),
            Cmd::LoadSelection => self.grid.request = Some(grid::Request::LoadSelection),
            Cmd::Notes => self.notes.list_open = !self.notes.list_open,
            Cmd::AddNote => self.notes.edit_at(self.grid.note_range()),
            Cmd::Bookmark => self.grid.marks.ask = Some(grid::MarkAsk::Bookmark(self.grid.bookmark_cell())),
            Cmd::Bookmarks => self.notes.bookmarks_open = !self.notes.bookmarks_open,
            Cmd::BookmarkStep(forward) => self.grid.step_bookmark(forward),
            Cmd::Map(forward) => self.grid.step_map(forward),
            Cmd::FollowPointer => self.grid.follow_pointer(),
            Cmd::LogicalAddresses => self.grid.set_logical(!self.grid.marks.logical),
            Cmd::MapTable(command) => self.maps.table_command(command),
        }
    }

    /// Byte edits belong to their own grid. Map definitions are shared, so their
    /// undo stack must also be shared and ordered across all version windows.
    pub(crate) fn collect_map_history(&mut self) {
        for (label, changes, order) in self.maps.undo_steps.drain(..) {
            if self.session.managed {
                self.session.map_history.borrow_mut().record_definitions(label, changes, order);
            } else {
                self.grid.changes.record_definitions(label, changes, order);
            }
        }
    }

    pub(crate) fn shared_map_undo(&mut self, ui: &mut egui::Ui) {
        if !self.session.managed || !self.project.as_ref().is_some_and(Project::is_writable) {
            return;
        }
        self.collect_map_history();
        let history = self.session.map_history.borrow();
        let undo = history
            .undo_label()
            .is_some_and(|label| ui.small_button("Undo map").on_hover_text(format!("Undo {label} in all versions")).clicked());
        let redo = history
            .redo_label()
            .is_some_and(|label| ui.small_button("Redo map").on_hover_text(format!("Redo {label} in all versions")).clicked());
        drop(history);
        if undo || redo {
            self.undo_map_definition(redo);
        }
    }

    pub(crate) fn undo_map_definition(&mut self, redo: bool) {
        let Some(project) = self.project.as_mut().filter(|p| p.is_writable()) else { return };
        let mut history = self.session.map_history.borrow_mut();
        let step = if redo { history.stage_redo(&mut self.grid.image) } else { history.stage_undo(&mut self.grid.image) };
        match step {
            Ok(Some((label, mut pending))) => {
                if self.maps.put_back(project, std::mem::take(&mut pending.packs), pending.order.take()) {
                    self.grid.note = Some(format!("{} {label} for all versions", if redo { "Redid" } else { "Undid" }));
                } else {
                    pending.reject(&mut history, &mut self.grid.image);
                }
            }
            Err(error) => self.maps.problem = Some(error),
            Ok(None) => {}
        }
    }

    pub(crate) fn open_browser(&mut self) {
        let s = &self.settings;
        let browser = self.browser.get_or_insert_with(|| {
            let root = s.projects_root.clone();
            let file = root.as_deref().and_then(crate::app::settings::index_file);
            let columns = if s.columns.is_empty() { browser::default_columns() } else { s.columns.clone() };
            let mut b = browser::Browser::new(root, file, columns, s.sort, s.descending);
            b.options = s.list_options;
            b.set_filters(s.list_filters.clone());
            b
        });
        browser.focus_search();
        browser.problem = None;
        self.screen = self.screen.browse();
    }

    pub(crate) fn show_open_browser(&mut self, ui: &mut egui::Ui) {
        let Some(b) = self.workspace.open_list.as_mut() else { return };
        b.open_editors.clone_from(&self.workspace.editors);
        b.columns = browser::tidy_columns(self.settings.columns.clone());
        b.options = self.settings.list_options;
        let action = b.show(ui, false);
        if std::mem::take(&mut b.layout_changed) {
            self.settings.columns = b.columns.clone();
            self.settings.list_options = b.options;
            if let Some(folder) = &mut self.browser {
                folder.columns.clone_from(&b.columns);
                folder.options = b.options;
            }
            self.settings.save();
        }
        self.handle_browser_action(ui, action);
    }

    pub(crate) fn show_browser(&mut self, ui: &mut egui::Ui) {
        let can_close = self.screen == Screen::ProjectsOverEditor;
        let Some(b) = &mut self.browser else { return };
        if b.root() != self.settings.projects_root.as_deref() {
            let root = self.settings.projects_root.clone();
            let file = root.as_deref().and_then(crate::app::settings::index_file);
            b.set_root(root, file);
        }
        b.workspace = self.workspace.enabled || self.session.managed;
        b.open_here = self.project.as_ref().map(|p| p.root().to_path_buf());
        b.open_elsewhere = self.compare.open_projects.iter().map(|(root, ..)| root.clone()).collect();
        b.open_editors.clone_from(&self.versions.open_editors);
        b.pair_target = self.workspace.pair_target;
        let action = if self.workspace.enabled {
            let account = self.application.account();
            let actions = browser::WorkspaceActions { recent: &self.settings.recent, online_services: account.as_ref().map(|a| a.name()) };
            b.show_with_actions(ui, can_close, Some(actions))
        } else {
            b.show(ui, can_close)
        };
        if std::mem::take(&mut b.layout_changed) {
            self.settings.columns = b.columns.clone();
            self.settings.sort = Some(b.sort);
            self.settings.descending = b.descending;
            self.settings.list_filters = b.filters.clone();
            self.settings.list_options = b.options;
            self.settings.save();
        }
        self.handle_browser_action(ui, action);
    }

    fn handle_browser_action(&mut self, ui: &mut egui::Ui, action: browser::Action) {
        match action {
            browser::Action::ManageWindows => self.workspace.manage_windows = true,
            browser::Action::CloseProject(path) => self.asks.push(windows::Ask::CloseProject(path)),
            browser::Action::Nothing => {}
            browser::Action::ProjectLog(request) => self.logs.start(ui.ctx(), *request),
            browser::Action::Close => self.screen = self.screen.dismiss_browser(),
            browser::Action::OpenRecent(path) => self.open_recent(path),
            browser::Action::OpenContainer => self.run(ui.ctx(), chrome::Cmd::OpenContainer),
            browser::Action::Open(path) => {
                if self.project.as_ref().is_some_and(|p| p.root() == path) {
                    self.screen = self.screen.dismiss_browser();
                    return;
                }
                self.load_project(ProjectTarget::Open(path));
            }
            // Another editor window; this one keeps its project.
            browser::Action::OpenNewWindow(path) => {
                self.screen = self.screen.dismiss_browser();
                self.asks.push(windows::Ask::NewWindow(Some(path)));
            }
            // Already open in another window: that window comes to the front.
            browser::Action::ShowWindow(path) => self.asks.push(windows::Ask::NewWindow(Some(path))),
            // Open, then move the working copy to the version chosen in the
            // preview, asking first if it has unsaved edits.
            browser::Action::OpenVersionElement(path, version, element, targets) => {
                self.screen = self.screen.dismiss_browser();
                self.asks.push(windows::Ask::OpenVersionElement(path, version, element, targets));
            }
            browser::Action::PairVersions(request) => {
                self.screen = self.screen.dismiss_browser();
                self.asks.push(windows::Ask::PairVersions(request));
            }
            browser::Action::OpenVersionWindow(path, version) => {
                self.screen = self.screen.dismiss_browser();
                self.asks.push(windows::Ask::OpenVersion(path, version));
            }
            browser::Action::OpenAt(path, version) if self.workspace.enabled || self.session.managed => {
                self.asks.push(windows::Ask::OpenVersion(path, version));
            }
            browser::Action::OpenAt(path, version) => {
                if self.load_project(ProjectTarget::Open(path)) {
                    self.work_from_version(&version);
                }
            }
            browser::Action::Delete(path) if self.workspace.editors.iter().any(|d| crate::app::session::same_path(&d.root, &path)) => {
                self.report_problem("Close this project's editors before deleting it.".to_string());
            }
            browser::Action::SaveProperties(path, values)
                if self.workspace.editors.iter().any(|d| crate::app::session::same_path(&d.root, &path)) =>
            {
                self.asks.push(windows::Ask::SaveProperties(path, values));
            }
            browser::Action::Delete(path) => self.delete_project(path),
            browser::Action::SaveProperties(path, values) => self.save_properties(&path, &values),
            browser::Action::NewProject => self.choose(crate::app::start::Choice::NewProject),
            browser::Action::NewChips => self.choose(crate::app::start::Choice::NewChips),
            browser::Action::ImportOls => self.choose(crate::app::start::Choice::ImportOls),
            browser::Action::ImportOlsFolder => self.choose(crate::app::start::Choice::ImportOlsFolder),
            browser::Action::Import => self.choose(crate::app::start::Choice::ImportProject),
            browser::Action::ImportPack => self.choose_pack(),
            browser::Action::SaveAsOneFile(path) => self.save_as_one_file(path),
            browser::Action::Backup => self.shell.prefs.open_at(prefs_ui::Page::Backup),
            browser::Action::ChooseRoot => {
                let mut dialog = rfd::FileDialog::new().set_title("Choose the folder that holds your projects");
                if let Some(r) = &self.settings.projects_root {
                    dialog = dialog.set_directory(r);
                }
                if let Some(root) = dialog.pick_folder() {
                    self.set_projects_root(root);
                }
            }
        }
    }

    /// The go-to window (`Ctrl+G`): an offset or a relative move, the last
    /// positions jumped from, and the bookmarks.
    pub(crate) fn show_goto(&mut self, ctx: &egui::Context, just_opened: bool) {
        use le_ui::dialog;
        let mut open = true;
        let mut target = None;
        let grid = &self.grid;
        let top = app::placing::tool_top(ctx);
        dialog::window(ctx, "Go to")
            .default_width(466.)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, top))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 6.;
                ui.horizontal_wrapped(|ui| {
                    ui.weak("Offset");
                    ui.monospace(format!("{:08X}", grid.cursor));
                    ui.separator();
                    ui.weak("File size");
                    ui.monospace(format!("0x{:X} bytes", grid.image.len()));
                });
                ui.horizontal(|ui| {
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.tools.goto_text)
                            .desired_width((ui.available_width() - 90.).max(100.))
                            .margin(egui::Margin::symmetric(8, 6))
                            .font(egui::TextStyle::Monospace)
                            .hint_text("offset, @address, map or note"),
                    );
                    field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Go to address, map or note"));
                    if field.changed() {
                        self.tools.goto_error = None;
                    }
                    if just_opened {
                        field.request_focus();
                    }
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if dialog::primary(ui, "Go", !self.tools.goto_text.trim().is_empty()).clicked() || enter {
                        match nav::resolve_goto(&self.tools.goto_text, &grid.goto_context()) {
                            Ok(t) => target = Some(t),
                            Err(e) => {
                                self.tools.goto_error = Some(e);
                                field.request_focus();
                            }
                        }
                    }
                });
                if let Some(e) = &self.tools.goto_error {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                let room = (ctx.content_rect().height() - top - 205.).max(80.);
                egui::ScrollArea::vertical().min_scrolled_height(room).max_height(room).show(ui, |ui| {
                    ui.weak("Try 1A2B, 0x1A2B or $1A2B. Use +100 or -100 for relative moves.");
                    if let Some(t) = nav::goto_extras(ui, &self.tools.goto_text, &grid.goto_context()) {
                        target = Some(t);
                    }
                    let recent: Vec<usize> = grid.history.recent().collect();
                    if !recent.is_empty() {
                        ui.separator();
                        dialog::heading(ui, "Recent positions");
                        ui.horizontal_wrapped(|ui| {
                            for at in recent {
                                if ui.button(egui::RichText::new(format!("{at:08X}")).monospace()).clicked() {
                                    target = Some(at);
                                }
                            }
                        });
                    }
                    let marks: Vec<(u8, usize)> = grid.bookmarks.iter().collect();
                    let labelled = grid.marks.bookmarks();
                    if !marks.is_empty() || !labelled.is_empty() {
                        ui.separator();
                        dialog::heading(ui, "Bookmarks");
                        ui.horizontal_wrapped(|ui| {
                            for (slot, at) in marks {
                                let text = egui::RichText::new(format!("{slot}   {at:08X}")).monospace();
                                if ui.button(text).on_hover_text(format!("Ctrl+{slot}")).clicked() {
                                    target = Some(at);
                                }
                            }
                            // A window this size has room for a few dozen; the bookmarks list has them all.
                            for b in labelled.iter().take(40) {
                                let text = egui::RichText::new(format!("{:08X}  {}", b.at, b.label)).monospace();
                                if ui.button(text).clicked() {
                                    target = Some(b.at);
                                }
                            }
                        });
                    }
                });
            });
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            open = false;
        }
        if let Some(t) = target {
            self.grid.jump(t);
            open = false;
        }
        self.tools.goto_open = open;
    }

    /// Save or load a selection as an `.ltsel` file (`Ctrl+W` / `Ctrl+R`).
    pub(crate) fn selection_file(&mut self, request: grid::Request) {
        use le_core::selection::{EXTENSION, SavedSelection};
        let folder = self.project.as_ref().map(|p| p.root().to_path_buf());
        let element = self.project.as_ref().map(|p| p.active_element().element_id.clone());
        let mut dialog = rfd::FileDialog::new().add_filter("Selection", &[EXTENSION]);
        if let Some(folder) = &folder {
            dialog = dialog.set_directory(folder);
        }
        match request {
            grid::Request::SaveSelection => {
                if !self.grid.has_selection() {
                    self.grid.note = Some("nothing is selected".into());
                    return;
                }
                let Some(path) = dialog.set_title("Save selection").set_file_name(format!("selection.{EXTENSION}")).save_file() else {
                    return;
                };
                let saved = SavedSelection::from_selection(&self.grid.full_selection(), &self.grid.layout(), element);
                self.grid.note = Some(match std::fs::write(&path, saved.to_json()) {
                    Ok(()) => format!("selection saved to {}", path.display()),
                    Err(e) => format!("selection not saved: {e}"),
                });
            }
            grid::Request::Change(_)
            | grid::Request::Differences
            | grid::Request::Find
            | grid::Request::FindSelection
            | grid::Request::DefineMap
            | grid::Request::PreviewSelection
            | grid::Request::Map(..)
            | grid::Request::MapResize { .. } => {}
            grid::Request::LoadSelection => {
                let Some(path) = dialog.set_title("Load selection").pick_file() else { return };
                let loaded = le_core::project::fsio::read_bounded(&path, le_core::limits::MAX_SMALL_FILE_BYTES)
                    .map_err(|e| e.to_string())
                    .and_then(|b| String::from_utf8(b).map_err(|_| "not a selection file: it is not UTF-8 text".to_string()))
                    .and_then(|t| {
                        SavedSelection::parse_for_layout(&t, &self.grid.layout(), |id| {
                            if let Some(p) = &self.project
                                && id != p.active_element().element_id
                                && let Some(other) = p.manifest().elements.iter().find(|e| e.element_id == id)
                            {
                                return Err(format!("Switch to {} to load this selection.", other.name));
                            }
                            Ok(())
                        })
                    });
                match loaded {
                    Ok(ranges) => {
                        self.grid.select_ranges(ranges);
                        self.grid.note = Some(format!("{} cells selected from {}", self.grid.selected_cells(), path.display()));
                    }
                    Err(e) => self.grid.note = Some(format!("selection not loaded: {e}")),
                }
            }
        }
    }

    /// Keep bookmark changes with the project. Without a writable project
    /// they last until it closes.
    pub(crate) fn save_bookmarks(&mut self) {
        if !self.grid.bookmarks.changed {
            return;
        }
        self.grid.bookmarks.changed = false;
        let Some(project) = self.project.as_mut().filter(|p| p.is_writable()) else { return };
        let element = project.active_element().element_id.clone();
        // Slots belong to the whole project. Only an explicit assignment
        // to a slot can displace another element's bookmark.
        let mut marks: Vec<_> =
            self.grid.bookmarks.iter().map(|(slot, at)| le_core::project::Bookmark::in_file(slot, &element, at as u64)).collect();
        marks.extend(project.bookmarks().iter().filter(|b| b.element_id != element).cloned());
        if let Err(e) = project.set_bookmarks(marks) {
            self.grid.note = Some(format!("bookmarks not saved: {e}"));
        }
    }

    /// Write the working copy to a file: format by the extension chosen.
    fn export_file(&mut self) {
        let Some(p) = &self.project else { return };
        let name = crate::project::export_name::for_working_copy(&self.settings.export_name, p, self.grid.image.data());
        let title = if crate::project::chips::Split::for_project(p) {
            "Choose a base name for LOW/HIGH (.bin) or export one combined file"
        } else {
            "Export the working copy"
        };
        let Some(path) = rfd::FileDialog::new()
            .set_title(title)
            .set_file_name(name)
            .add_filter("Binary", &["bin"])
            .add_filter("Intel HEX", &["hex"])
            .add_filter("Motorola S-record", &["s19", "s28", "s37", "srec", "mot"])
            .save_file()
        else {
            return;
        };
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let format = match ext.as_str() {
            "hex" | "ihex" => le_core::formats::FileFormat::IntelHex,
            "s19" | "s28" | "s37" | "srec" | "mot" => le_core::formats::FileFormat::SRecord,
            _ => le_core::formats::FileFormat::Binary,
        };
        // Bind the confirmation and any reports to exactly this working copy.
        let checks = crate::checksum_ui::ExportChecks::capture(p, self.plugins.providers());
        let error = checks.as_ref().err().cloned();
        let mut ask = crate::project::formats_io::ExportAsk::for_checked_document(path, format, &self.grid, p, checks.ok());
        let state = self.tools.checksums.export_state(&self.grid);
        ask.checksums = state.summary.map(|s| {
            let found = if s.all_ok() { "all OK".to_string() } else { s.label() };
            format!("The checksum blocks defined in the Checksums window: {found}. They use generic algorithms or a plugin's or extension's methods, none of them qualified for this ECU by LlandowEditor.")
        });
        ask.cannot_check = self.tools.checksums.cannot_check(&self.grid);
        if let Some(why) = error {
            ask.cannot_check.push(why);
        }
        ask.signed_in = self.online();
        ask.online = self.services().map(|s| crate::services::online::ExportCheck::new(s, p, self.grid.image.data()));
        self.tools.export_ask = Some(ask);
    }

    /// Write a confirmed export: first, for Fix and export, the online
    /// corrections as one edit of the working copy, rechecked against the
    /// files the service saw. The online check's outcome goes in the receipt.
    pub(crate) fn export_checked(&mut self, ask: crate::project::formats_io::ExportAsk, base: u32) {
        let Some(project) = self.project.as_ref() else { return };
        if !ask.matches(&self.grid, project) {
            self.grid.note = Some("Not exported. The document has changed. Open Export again to review the current file.".into());
            return;
        }
        let split = ask.split.as_ref().filter(|s| s.enabled);
        if let Some(pair) = split
            && let Err(e) = pair.validate(project, self.grid.image.len())
        {
            self.grid.note = Some(format!("Not exported. {e}"));
            return;
        }
        let current = crate::checksum_ui::ExportChecks::capture(project, self.plugins.providers());
        if let Some(local) = &ask.local
            && !current.as_ref().is_ok_and(|checks| local.matches(checks))
        {
            self.grid.note = Some("Not exported. Checksum settings or providers have changed. Open Export again.".into());
            return;
        }
        let mut methods = Vec::new();
        let mut before = None;
        let mut copy = None;
        if ask.local_only {
            let Some(Ok(bytes)) = &ask.local_preview else {
                self.grid.note = Some("Not exported. Review the corrected image first.".into());
                return;
            };
            if ask.local.is_none() || ask.fix {
                self.grid.note = Some("Not exported. Review one set of corrections at a time.".into());
                return;
            }
            copy = Some(bytes.clone());
        } else if let Some(check) = &ask.online {
            if check.has_result() && (!self.online() || !check.matches(project, self.grid.image.data())) {
                self.grid.note = Some("Not exported. The account or original has changed. Check again.".into());
                return;
            }
            if ask.fix {
                let original = crate::services::online::stock_original(project);
                let verified = original.and_then(|o| check.export_copy(o, self.grid.image.data()));
                match verified {
                    Ok(bytes) if ask.online_only => copy = Some(bytes),
                    Ok(bytes) => {
                        let Ok(proposal) = check.fix(project.original(project.active_index()).unwrap_or_default(), self.grid.image.data())
                        else {
                            self.grid.note = Some("Not exported. The correction could not be verified.".into());
                            return;
                        };
                        before = Some(self.grid.image.data().to_vec());
                        self.grid.commit(proposal);
                        if self.grid.image.data() != bytes {
                            self.grid.note = Some("Not exported. The correction could not be applied.".into());
                            return;
                        }
                    }
                    Err(why) => {
                        self.grid.note = Some(format!("Not exported. The checksums were not corrected. {why}"));
                        return;
                    }
                }
            }
            if let Some(state) = check.outcome() {
                let state = if ask.fix { "corrected and rechecked by the online service".to_string() } else { state };
                methods.push(le_core::project::receipts::ChecksumMethodUse {
                    block: "online check".into(),
                    method_id: "checksums.correct".into(),
                    method_version: String::new(),
                    state,
                    provider: None,
                });
            }
        }
        if !self.pass_edits_to_project() {
            return;
        }
        let image = self.grid.image.data();
        let checks = crate::project::formats_io::Readback {
            checks: current.as_ref().ok(),
            before: if copy.is_some() { Some(image) } else { before.as_deref() },
            online: &methods,
            unavailable: current.as_ref().err().map(String::as_str),
        };
        let output = copy.as_deref().unwrap_or(image);
        let user = crate::project::details::os_user();
        let note = if let Some(pair) = split {
            let Some(project) = self.project.as_mut() else { return };
            pair.export(project, output, &user, checks).unwrap_or_else(|e| format!("Export error. {e}"))
        } else {
            crate::project::formats_io::write_checked(self.project.as_mut(), &ask.path, output, ask.options(base), &user, checks)
        };
        self.grid.note = Some(note);
        self.versions.refresh();
    }
}

#[cfg(test)]
mod export_tests {
    use super::*;
    use le_core::formats::FileFormat;

    #[test]
    fn vehicle_title_uses_live_project_properties_and_hides_them_outside_the_editor() {
        use le_core::index::keys;
        let dir = crate::services::extensions::tests::TempDir::new("title");
        let mut app = crate::tests::app(&egui::Context::default());
        app.project = Some(Project::create(&dir.0.join("title.ltproj"), "Test", vec![0; 32]).unwrap());
        assert_eq!(app.chrome_state(true).title, "Test  ·  Original  —  LlandowEditor");
        app.project.as_mut().unwrap().set_property(keys::LICENCE_PLATE, "AB12 CDE").unwrap();
        assert!(app.chrome_state(true).title.contains("Reg AB12 CDE"));
        app.project.as_mut().unwrap().set_property(keys::VIN, "TEST0000000000001").unwrap();
        assert!(app.chrome_state(true).title.contains("Reg AB12 CDE  ·  VIN TEST0000000000001"));
        assert_eq!(app.chrome_state(false).title, "Test  —  LlandowEditor");
    }

    #[test]
    fn stale_export_does_not_replace_a_file_or_issue_a_receipt() {
        let dir = crate::services::extensions::tests::TempDir::new("stale-export");
        let mut app = crate::tests::app(&egui::Context::default());
        let first = dir.0.join("first.ltproj");
        drop(Project::create(&first, "A", vec![0; 4096]).unwrap());
        assert!(app.load_project(ProjectTarget::Open(first)));
        let path = dir.0.join("out.bin");
        std::fs::write(&path, b"previous").unwrap();
        let ask =
            crate::project::formats_io::ExportAsk::for_document(path.clone(), FileFormat::Binary, &app.grid, app.project.as_ref().unwrap());
        app.grid.type_nibble(10);
        app.export_checked(ask, 0);
        assert_eq!(std::fs::read(&path).unwrap(), b"previous");
        assert!(app.project.as_ref().unwrap().receipts().unwrap().is_empty());
        let ask =
            crate::project::formats_io::ExportAsk::for_document(path.clone(), FileFormat::Binary, &app.grid, app.project.as_ref().unwrap());
        app.export_checked(ask, 0);
        assert_eq!(std::fs::read(path).unwrap(), app.grid.image.data());
        assert_eq!(app.project.as_ref().unwrap().receipts().unwrap().len(), 1);
    }
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;
    use chrome::Cmd;
    use egui_kittest::{Harness, kittest::Queryable};

    type ClipboardHarness = Harness<'static, (EditorWindow, Option<Cmd>)>;

    fn harness() -> ClipboardHarness {
        let app = crate::tests::app(&egui::Context::default());
        crate::test_harness().with_size([1200.0, 800.0]).with_context_setup(theme::apply).build_ui_state(
            |ui, (app, cmd): &mut (EditorWindow, Option<Cmd>)| {
                app.frame(ui, None);
                if let Some(cmd) = cmd.take() {
                    app.run(ui.ctx(), cmd);
                }
            },
            (app, None),
        )
    }

    fn requested_paste(h: &ClipboardHarness) -> bool {
        h.output().viewport_output.values().any(|v| v.commands.iter().any(|cmd| matches!(cmd, ViewportCommand::RequestPaste)))
    }

    #[test]
    fn toolbar_paste_targets_the_hex_cursor_even_with_map_focus_and_waits_for_apply() {
        let mut h = harness();
        h.run();
        let grid = &mut h.state_mut().0.grid;
        grid.move_cursor(3, true);
        let expected = grid.copy_text(clip::ClipFormat::Tsv);
        h.state_mut().1 = Some(Cmd::Copy);
        h.step();
        assert!(h.output().platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(s) if s == &expected)));

        h.state_mut().0.grid.move_cursor(8, false);
        h.state_mut().1 = Some(Cmd::Paste);
        h.step();
        assert!(requested_paste(&h));
        assert!(h.state().0.grid.marks.paste.is_none());

        // eframe returns the clipboard contents in the next viewport frame.
        let grid = &mut h.state_mut().0.grid;
        grid.keys_elsewhere = true;
        grid.move_cursor(16, false);
        h.event(egui::Event::Paste("12 34 56 78".into()));
        h.step();
        h.run();
        assert_eq!(h.state().0.grid.marks.paste.as_ref().unwrap().at, 8);
        assert_eq!(h.state().0.grid.image.changed_bytes(), 0);
        h.get_by_label("Apply").click();
        h.run();
        assert_eq!(&h.state().0.grid.image.data()[8..12], &[0x12, 0x34, 0x56, 0x78]);
        h.state_mut().0.grid.undo();
        assert_eq!(h.state().0.grid.image.changed_bytes(), 0);
    }

    #[test]
    fn switching_documents_discards_a_late_paste_and_read_only_projects_cannot_request_one() {
        let dir = crate::services::extensions::tests::TempDir::new("paste");
        let root = dir.0.join("ReadOnly.ltproj");
        let _writer = Project::create(&root, "Read only", vec![0; 4096]).unwrap();
        let mut h = harness();
        h.state_mut().1 = Some(Cmd::Paste);
        h.step();
        assert!(requested_paste(&h));
        assert!(h.state_mut().0.load_project(ProjectTarget::Open(root)));
        assert!(!h.state().0.project.as_ref().unwrap().is_writable());
        h.event(egui::Event::Paste("DE AD".into()));
        h.step();
        assert!(h.state().0.grid.marks.paste.is_none());
        h.state_mut().1 = Some(Cmd::Paste);
        h.step();
        assert!(!requested_paste(&h));
        assert!(h.state().0.grid.note.as_deref().is_some_and(|note| note.contains("read-only")));
    }
}
