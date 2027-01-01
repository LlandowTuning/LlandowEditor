//! One egui pass. The cover gates all document access, including deferred
//! opens. Browser and start screens still pump providers and imports.

use crate::maps_ui::MapsRequest;
use crate::*;

impl EditorWindow {
    pub(crate) fn cancel_hosted_imports(&mut self) {
        self.maps.cancel_hosted();
        if let Some(job) = &mut self.tools.ols_import {
            job.interrupt();
        }
        if self.tools.incoming.as_ref().is_some_and(|job| job.account_only()) {
            self.tools.incoming = None;
        }
        self.tools.online.containers.revoke();
        if self.tools.new_project.as_ref().is_some_and(|dialog| dialog.rebuild.as_ref().is_none_or(|r| r.registered.is_none())) {
            self.tools.new_project = None;
        }
        if self.tools.import_wizard.as_ref().is_some_and(|w| w.conversion.is_some() && w.registered.is_none()) {
            self.tools.import_wizard = None;
        }
    }

    /// Single-window harnesses exercise the same desktop queue as Windows.
    #[cfg(test)]
    pub(crate) fn frame(&mut self, ui: &mut egui::Ui, cpu_usage: Option<f32>) {
        self.render_frame(ui, cpu_usage);
        self.application.clone().pump(ui.ctx(), std::iter::once(self));
    }

    pub(crate) fn render_frame(&mut self, ui: &mut egui::Ui, cpu_usage: Option<f32>) {
        let frame_start = self.timing.begin();
        // In the main window, and only when it is not saying something else already.
        if !self.session.secondary && self.project_problem.is_none() {
            self.project_problem = crate::app::settings::take_save_note();
        }
        if !self.session.secondary && self.plugins.startup_login(ui.ctx()) {
            self.tools.agent.stop();
            self.draw_chrome(ui, true);
            return;
        }
        self.grid.advanced.refresh(self.project.as_ref(), &self.settings.map_preferences);
        let covered = self.begin_extensions(ui.ctx());
        if covered || !self.online() {
            self.cancel_hosted_imports();
        }
        if covered {
            self.tools.incoming = None;
            self.tools.ols_confirm = None;
            self.tools.new_project = None;
            self.tools.import_wizard = None;
        }
        if covered || self.session.recovery.is_some() {
            self.tools.agent.stop();
        }
        if !self.session.saw_account && self.application.has_account() {
            self.session.saw_account = true;
            self.identity.wait_for_plugins |= self.project.is_some();
        }
        self.receive_paste(ui.ctx(), covered);
        let Some(chrome) = self.draw_chrome(ui, covered) else { return };
        if self.show_recovery(ui.ctx()) {
            return;
        }
        crate::browser::show_job(ui.ctx(), self.browser.as_mut());
        self.plugins.pump(ui.ctx());
        self.grid.shading = self.settings.hex_shading;
        self.tools.checksums.auto_check = self.settings.checksum_auto_check;
        self.grid.steps_original_only = self.settings.diff_steps_original_only;
        self.tools.checksums.refresh(&mut self.grid, self.project.as_ref(), self.plugins.providers());
        let online = self.online();
        self.background_work(ui.ctx(), online);
        self.chip_dialog(ui.ctx());
        self.new_project_dialog(ui.ctx());
        self.take_drops(ui);
        self.choose_csv(ui.ctx());
        self.show_zip(ui.ctx());
        self.show_pack(ui.ctx());
        self.project_logs_ui(ui.ctx());
        self.maps.poll_analyser(ui.ctx(), self.settings.theme, self.settings.font_size);
        if self.workspace.enabled {
            self.show_workspace(ui);
            // Only extraction can start from Workspace. Other online tools need a document.
            let services = self.services();
            if let Some(effect) = self.tools.online.containers.show(ui.ctx(), services, online) {
                self.tools.online.containers.open = false;
                self.open_container_result(effect);
            }
            self.finish_frame(ui.ctx(), frame_start, cpu_usage);
            return;
        }
        if self.show_project_picker(ui) {
            self.finish_frame(ui.ctx(), frame_start, cpu_usage);
            return;
        }
        if let Some(b) = &mut self.timing.bench {
            b.drive(&mut self.grid, &mut self.plot, &mut self.show_plot);
        }
        let keys = self.shell(ui.ctx());
        if self.screen != Screen::Editor {
            ui.ctx().request_repaint();
            return;
        }
        self.edit_dialogs(ui, &keys);
        self.project_tools(ui);
        self.history_window(ui.ctx());
        self.help_dialogs(ui, &keys);
        self.status_bar(ui, &keys);
        self.project_toolbar(ui);
        self.map_list(ui);
        self.data_inspector(ui);
        self.similar_maps(ui);
        self.editor_views(ui, &chrome, online);
        // Both the sidebar and Map manager have now had a chance to request a scan.
        if self.maps.requests.take_if(|r| *r == MapsRequest::SavedDtc).is_some() {
            self.run(ui.ctx(), chrome::Cmd::SavedDtcTable);
            ui.ctx().request_repaint();
        }
        if self.maps.requests.take_if(|r| *r == MapsRequest::Import).is_some() {
            self.run(ui.ctx(), chrome::Cmd::ImportMapList);
            ui.ctx().request_repaint();
        }
        if self.maps.requests.take_if(|r| *r == MapsRequest::CursorScan).is_some() {
            self.plugins.want_cursor_scan(ui.ctx(), &self.grid, self.project.as_ref());
        }
        if let Some(MapsRequest::Resync(owner)) = self.maps.requests.take_if(|r| matches!(r, MapsRequest::Resync(_))) {
            self.plugins.resync(ui.ctx(), &self.grid, self.project.as_ref(), &owner);
        } else if self.maps.requests.take_if(|r| *r == MapsRequest::Detect).is_some() {
            self.run(ui.ctx(), chrome::Cmd::DetectMaps);
        }
        if self.pass_edits_to_project() {
            self.export_dialog(ui.ctx(), online);
            self.version_dialogs(ui.ctx());
        }
        self.comparison_dialog(ui.ctx());
        self.compare_many_dialog(ui.ctx());
        self.save_bookmarks();
        self.autosave_view();
        self.grid_requests(ui.ctx());
        self.project_properties(ui.ctx(), online);
        self.agent_frame(ui.ctx());
        self.finish_frame(ui.ctx(), frame_start, cpu_usage);
    }

    fn begin_extensions(&mut self, ctx: &egui::Context) -> bool {
        // An extension that waits for the user to accept what it does asks first; once accepted
        // it starts at once and takes the account slot.
        if self.session.secondary {
            return false;
        }
        self.plugins.extensions.show_acceptance(ctx);
        if let Some(started) = self.plugins.extensions.take_started() {
            self.application.attach(started, ctx);
        }
        let mut account = self.application.account_mut();
        if let Some(account) = account.as_deref_mut() {
            account.begin_frame();
            if account.take_startup_prompt() {
                self.plugins.open_account();
            }
        }
        let covered = account.as_deref().is_some_and(|a| a.covers());
        if let Some(note) = account.as_deref_mut().and_then(|a| a.take_report()) {
            // On the start screen the status bar is not drawn: say it where the user is looking.
            if self.project.is_none() {
                self.project_problem.get_or_insert_with(|| note.clone());
            }
            self.extension_note = Some(note);
        }
        // Services of the extension are on offer while it runs and does not cover the editor.
        self.plugins.sync_extension(account.as_deref(), covered);
        // The extension's map detector is offered only while it does not cover the editor.
        self.plugins.set_detector(account.as_deref().filter(|a| !covered && a.state().is_ready()).and_then(|a| a.map_detector()));
        covered
    }

    fn draw_chrome(&mut self, ui: &mut egui::Ui, covered: bool) -> Option<chrome::State> {
        // The title bar is on every screen; the ribbon only over the editor.
        let editor = !covered && !self.workspace.enabled && self.screen == Screen::Editor;
        let chrome_state = self.chrome_state(editor);
        self.shell.chrome.show_management = !editor && !covered;
        let mut cmds = if self.workspace.enabled && !covered {
            self.workspace.chrome(ui);
            Vec::new()
        } else {
            self.shell.chrome.show(ui, &chrome_state)
        };
        if editor && self.shell.chrome.backstage {
            self.shell.chrome.recent.clone_from(&self.settings.recent);
            cmds.extend(self.shell.chrome.backstage(ui, &chrome_state));
        }
        let backstage = editor && self.shell.chrome.backstage;
        for cmd in cmds {
            self.run(ui.ctx(), cmd);
        }
        if backstage {
            return None;
        }
        if let Some(mut account) = self.application.account_mut() {
            if covered {
                account.show_cover(ui);
                if self.timing.interactive_ms.is_none() && self.timing.covered_since.is_none() {
                    self.timing.covered_since = Some(Instant::now());
                }
                // Locked: plugins stop (EXT-7).
                self.plugins.lock();
                self.maps.disconnect_analyser();
                return None;
            }
            if let Some(since) = self.timing.covered_since.take() {
                self.timing.check_ms += since.elapsed().as_secs_f64() * 1e3;
            }
        }
        Some(chrome_state)
    }

    fn background_work(&mut self, ctx: &egui::Context, online: bool) {
        if let Some(target) = self.session.pending_project.take() {
            self.load_project(target);
        }
        self.resume_deferred();
        self.poll_local_identification();
        if online
            && !self.versions.awaiting_switch()
            && self.plugins.has_pending_maps()
            && let (Some(services), Some(project)) = (self.services(), self.project.as_ref())
        {
            self.plugins.review_identification_maps(&self.grid, project, &services);
        }
        self.shell.feedback.pump(online, self.services(), ctx);
        let context = [
            ("Project open", if self.project.is_some() { "yes" } else { "no" }.to_string()),
            ("Running for", format!("{} min", self.timing.process_start.elapsed().as_secs() / 60)),
        ];
        if self.shell.feedback.show(ctx, &mut self.settings, &context) {
            self.settings.save();
        }
        self.identity.byte_order.observe(&self.grid.view);
        self.drive_incoming(ctx);
    }

    fn new_project_dialog(&mut self, ctx: &egui::Context) {
        if self.tools.new_project.is_none() {
            return;
        }
        let online = self.online();
        let services = self.services();
        if let Some(dialog) = &mut self.tools.new_project {
            let plan = dialog.rebuild.as_ref();
            let route = plan.and_then(|r| r.registered.as_ref());
            if route.is_some_and(|r| !r.available(self.plugins.services())) {
                self.tools.new_project = None;
                self.report_problem(crate::services::converting::NEED_SERVICE.into());
                return;
            }
            if route.is_none() && !plan.is_some_and(|r| r.has_native()) {
                dialog.update_session(services, online, ctx);
            }
            match dialog.show(ctx) {
                crate::project::new::Result::Open => {}
                crate::project::new::Result::Account => self.plugins.open_account(),
                crate::project::new::Result::Cancel => self.tools.new_project = None,
                crate::project::new::Result::Create => self.create_reviewed_project(),
            }
        }
    }

    fn show_project_picker(&mut self, ui: &mut egui::Ui) -> bool {
        if self.screen == Screen::Editor {
            return false;
        }
        self.plugins.show_management(ui.ctx(), self.application.account_mut().as_deref_mut());
        // With a projects folder chosen, go straight to the project list.
        if self.screen == Screen::Start && self.settings.projects_root.is_some() {
            self.open_browser();
            if let Some(problem) = self.project_problem.take() {
                self.report_problem(problem);
            }
        }
        if self.screen.browsing() {
            self.show_browser(ui);
        } else if let Some(choice) = crate::app::start::show(ui, self.project_problem.as_deref(), &self.settings.recent) {
            self.choose(choice);
        }
        true
    }

    fn edit_dialogs(&mut self, ui: &mut egui::Ui, keys: &keymap::Keymap) {
        // P shows or hides the plot. While editing, letters are data, never commands.
        if !self.grid.editing && !ui.ctx().text_edit_focused() {
            let toggles = ui.input(|i| keys.count(i, KeyAction::Plot, true));
            if toggles % 2 == 1 {
                self.show_plot = !self.show_plot;
            }
        }
        // F6 changes panes, also in the middle of typing bytes; a letter bound to it is data then.
        if self.split.is_some() && !self.grid.keys_elsewhere {
            let typed = !self.grid.editing && !ui.ctx().text_edit_focused();
            if ui.input(|i| keys.count(i, KeyAction::OtherPane, typed)) % 2 == 1 {
                self.run(ui.ctx(), chrome::Cmd::OtherPane);
            }
        }

        let open_goto = keys.pressed(ui.ctx(), KeyAction::GoTo);
        if open_goto {
            self.tools.goto_open = true;
            self.tools.goto_text.clear();
            self.tools.goto_error = None;
        }
        if self.tools.goto_open {
            self.show_goto(ui.ctx(), open_goto);
        }
        if keys.pressed(ui.ctx(), KeyAction::ViewProperties) {
            self.tools.view_props = !self.tools.view_props;
        }
        self.tools.change.show(ui.ctx(), &mut self.grid);
        self.tools.diff_list.show(ui.ctx(), &mut self.grid);
        self.tools.diff_list.changes.show(ui.ctx(), self.project.as_ref(), &mut self.grid, &self.maps.checksum_registry);
        if self.tools.strings.show(ui.ctx(), &mut self.grid) {
            self.settings.text_min_length = self.tools.strings.min_len;
            self.settings.save();
        }
        if let Some(mut hits) = self.tools.saved_matches.take()
            && hits.show(ui.ctx(), self)
        {
            self.tools.saved_matches = Some(hits);
        }
        if self.tools.find.open {
            let packs: Vec<(&le_core::maps::Pack, bool)> = self.project.as_ref().map(|p| p.pack_list().collect()).unwrap_or_default();
            let elements = self.project.as_ref().map(crate::find_ui::Memory::for_project).unwrap_or_default();
            let element = self.project.as_ref().map(|p| p.active_element().element_id.as_str());
            self.tools.find.set_pack_generation(self.project.as_ref().map(le_core::project::Project::pack_generation));
            self.tools.find.set_open_maps(self.maps.open_map_ids());
            self.tools.find.show(ui.ctx(), &mut self.grid, &packs, self.maps.folded(), &elements, element);
            if let Some((id, at)) = self.tools.find.open_hit.take()
                && let Some(index) = self.project.as_ref().and_then(|p| p.manifest().elements.iter().position(|m| m.element_id == id))
            {
                let mut find = std::mem::take(&mut self.tools.find);
                if self.switch_element(index) {
                    find.after_memory_change(&mut self.grid);
                    self.grid.jump_hit(at);
                }
                self.tools.find = find;
            }
        }
        self.drive_wide_search(ui.ctx());
        if self.tools.view_props {
            let mut view = self.grid.view.clone();
            let sample = self.grid.image.read(self.grid.cursor, view.mode);
            let mut shading = self.settings.hex_shading;
            if dataview_ui::window(ui.ctx(), &mut self.tools.view_props, &mut view, &mut shading, sample) {
                self.grid.set_view(view);
            }
            if shading != self.settings.hex_shading {
                self.change_shading(|s| *s = shading);
            }
        }
    }

    fn project_tools(&mut self, ui: &mut egui::Ui) {
        // A detector batch or a reviewed plugin proposal is one definition change.
        if let Some(d) = self.plugins.show(ui.ctx(), &mut self.grid, self.project.as_mut(), self.application.account_mut().as_deref_mut())
            && let Some(project) = self.project.as_mut()
            && !self.maps.sync_sources(project, d.label, d.changes)
        {
            self.plugins.report_save_failure(&mut self.grid);
        }
        let markers = self.tools.find.markers.take();
        self.notes.show(ui.ctx(), &mut self.grid, self.project.as_mut(), markers);
        self.grid.paste_window(ui.ctx());
        if let Some((pack_id, map_id)) = self.tools.find.open_map.take()
            && let Some(project) = &self.project
        {
            self.maps.reveal_map(project, &pack_id, &map_id, &mut self.grid);
        }
        // The theme's colours, with the user's on top.
        let colours = self.settings.colours.over(theme::Colours::for_theme(self.settings.theme));
        self.grid.colours = colours;
        theme::set_colours(colours);
        if self.tools.overview.show(ui.ctx(), &mut self.grid, self.project.as_ref(), &colours) {
            self.save_overview_settings();
        }
        if self.tools.report.open
            && let Some(p) = self.project.as_ref()
        {
            self.tools.report.show(ui.ctx(), p, &self.grid, &self.plugins.services().checksum_registry());
        }
        self.tools.hex_print.show(ui.ctx(), self.project.as_ref(), &self.grid);
        if self.tools.memories.open
            && let Some(p) = self.project.as_ref()
            && let Some((index, offset)) =
                self.tools.memories.show(ui.ctx(), p, &mut self.grid, &self.plugins.services().checksum_registry())
        {
            let rule = self.tools.memories.pending_rule();
            if self.switch_element(index)
                && let Some(p) = self.project.as_ref()
            {
                self.grid.jump(offset);
                self.tools.memories.reopen(rule, p, &self.grid, &self.plugins.services().checksum_registry());
            }
        }
        let before = self.grid.shading;
        self.tools.checksums.show(ui.ctx(), &mut self.grid, self.project.as_ref(), self.plugins.providers());
        let after = self.grid.shading;
        if after != before {
            self.change_shading(|s| *s = after);
        }
        // The window's own switch for the check that follows an edit is kept with the settings.
        if self.tools.checksums.auto_check != self.settings.checksum_auto_check {
            self.settings.checksum_auto_check = self.tools.checksums.auto_check;
            self.settings.save();
        }
        let (services, online) = (self.services(), self.online());
        if let Some(effect) = self.tools.online.show(ui.ctx(), &mut self.grid, self.project.as_ref(), services, online) {
            self.open_container_result(effect);
        }
    }

    fn open_container_result(&mut self, effect: crate::services::online::Effect) {
        use crate::services::online::Effect;
        match effect {
            Effect::ImportProject(path) => self.import_ols_projects(vec![path]),
            Effect::NewProject(path, bytes) => self.new_from_extraction(path, bytes),
        }
    }

    pub(crate) fn help_dialogs(&mut self, ui: &mut egui::Ui, keys: &keymap::Keymap) {
        self.help_window(ui.ctx(), keys);
        if keys.pressed(ui.ctx(), KeyAction::Shortcuts) {
            self.shell.shortcuts_open = !self.shell.shortcuts_open;
        }
        if self.shell.shortcuts_open {
            le_ui::dialog::window(ui.ctx(), "Keyboard shortcuts")
                .open(&mut self.shell.shortcuts_open)
                .default_width(680.)
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    let filter = &mut self.shell.shortcut_filter;
                    let search = ui.add(
                        egui::TextEdit::singleline(filter)
                            .hint_text("Filter by command or key")
                            .desired_width(f32::INFINITY)
                            .margin(egui::Margin::symmetric(8, 5)),
                    );
                    search.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Filter shortcuts"));
                    let query = filter.trim().to_lowercase();
                    let height = (ui.ctx().content_rect().height() - 210.).clamp(100., 475.);
                    egui::ScrollArea::both().max_height(height).min_scrolled_height(height).show(ui, |ui| {
                        let mut count = 0;
                        egui::Grid::new("shortcuts").num_columns(2).spacing([20.0, 4.0]).striped(true).show(ui, |ui| {
                            for (binding, what) in keys.shortcut_rows() {
                                if !query.is_empty() && !binding.to_lowercase().contains(&query) && !what.to_lowercase().contains(&query) {
                                    continue;
                                }
                                count += 1;
                                ui.label(egui::RichText::new(binding).monospace().color(theme::pal().accent));
                                ui.label(what);
                                ui.end_row();
                            }
                        });
                        if count == 0 {
                            ui.weak("No matches. Try another key or command.");
                        }
                    });
                    ui.separator();
                    ui.weak(if self.workspace.enabled || self.session.managed {
                        "Change shortcuts in Workspace > Settings > Keys."
                    } else {
                        "Change shortcuts in File > Preferences > Keys."
                    });
                    let palette = keys.shortcut(KeyAction::Palette);
                    if !palette.is_empty() {
                        ui.weak(format!("Press {palette} to find a command."));
                    }
                });
        } else {
            self.shell.shortcut_filter.clear();
        }
        let about_line = self.application.account().and_then(|a| a.about_line());
        self.shell.about.show(ui.ctx(), about_line.as_deref());
        self.shell.whats_new.show(ui.ctx());
        self.shell.outgoing.show(ui.ctx());
    }

    fn status_bar(&mut self, ui: &mut egui::Ui, keys: &keymap::Keymap) {
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(p) = self.project.as_ref().filter(|p| p.manifest().elements.len() > 1) {
                    let mut index = self.grid.element_index;
                    let label = |i: usize| {
                        let el = &p.manifest().elements[i];
                        format!("{} · {} · {} B", i + 1, el.name, el.length)
                    };
                    egui::ComboBox::from_label("Memory")
                        .selected_text(label(index))
                        .show_ui(ui, |ui| {
                            for i in 0..p.manifest().elements.len() {
                                ui.selectable_value(&mut index, i, label(i));
                            }
                        })
                        .response
                        .on_hover_text("Switch memory in this version. Edits are kept and the undo stack restarts.");
                    if index != self.grid.element_index {
                        self.switch_element(index);
                    }
                }
                if self.project.is_some() {
                    // The other review tools are on the ribbon's Project tab.
                    ui.menu_button(if self.maps.following() { "Follow cursor · on" } else { "Follow cursor" }, |ui| {
                        self.maps.follow_menu(ui);
                    })
                    .response
                    .on_hover_text("Open the editable map under the cursor as you move through the hex view");
                }
                if let Some(p) = &self.project {
                    self.tools.memories.status(ui, p, &self.grid);
                }
                self.tools.agent.status(ui);
                self.shared_map_undo(ui);
                if let Some(mut account) = self.application.account_mut() {
                    account.status_bar(ui);
                }
                let (lo, hi) = self.grid.selection();
                let value = self.grid.image.read(self.grid.cursor, self.grid.view.mode).unwrap_or(0);
                ui.monospace(format!("offset {:08X}", self.grid.cursor));
                ui.separator();
                let view = &self.grid.view;
                let digits = view.mode.hex_digits();
                let mut shown = format!("value {value:0digits$X}h = {} {}", view.format_value(value), view.unit);
                let original = self.grid.image.read_baseline(self.grid.cursor, view.mode).unwrap_or(value);
                if original != value {
                    shown.push_str(&format!("  (was {})", view.format_value(original)));
                }
                ui.monospace(shown.trim_end());
                ui.separator();
                if let Some(figures) = self.grid.selection_figures() {
                    let cells = self.grid.selected_cells();
                    let text = format!("selected {cells} cells, {lo:08X}–{hi:08X}");
                    let rest = self.status_after_selection(keys);
                    selection_label(ui, text, figures, &rest);
                    ui.separator();
                }
                ui.monospace(format!("{} changed", self.grid.image.changed_bytes()));
                ui.separator();
                let mut run = None;
                if let Some(paused) = self.pause_status() {
                    if status_chip(ui, Some(crate::theme::pal().warning()), paused, crate::compare::measure::PAUSED_TIP) {
                        run = Some(chrome::Cmd::PauseReference(false));
                    }
                    ui.separator();
                }
                if self.project.is_some() {
                    let p = crate::theme::pal();
                    let chip = self.tools.checksums.chip(&self.grid);
                    let colour = match chip.tone {
                        checksum_ui::Tone::Good => p.success(),
                        checksum_ui::Tone::Bad => ui.visuals().error_fg_color,
                        checksum_ui::Tone::Warn => p.warning(),
                        checksum_ui::Tone::Quiet => p.muted,
                    };
                    if status_chip(ui, Some(colour), &chip.text, &chip.tip) {
                        run = Some(chrome::Cmd::Checksums);
                    }
                    ui.separator();
                    let tip = "What the differences are measured against. Click to compare with another version or project.";
                    let linked = self.link.as_ref().and(self.project.as_ref());
                    let label = linked.and_then(|p| self.compare.live_baseline_label(p)).unwrap_or_else(|| self.compare.baseline_label());
                    if status_chip(ui, None, &label, tip) {
                        run = Some(chrome::Cmd::CompareWith);
                    }
                    ui.separator();
                }
                // Everything that reports on the work is at the right edge, in one place.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Frame timings are for development and benchmark runs.
                    if cfg!(feature = "dev-tools") || self.timing.bench.is_some() {
                        self.timing.show(ui);
                    }
                    if self.grid.editing {
                        ui.label("EDIT (Enter to leave)");
                    } else {
                        let shortcut = keys.shortcut(KeyAction::Help);
                        if !shortcut.is_empty() {
                            ui.weak(format!("Help ({shortcut})"));
                        }
                    }
                    if let Some(p) = &self.project {
                        ui.separator();
                        if let Some(problem) = &self.project_problem {
                            ui.colored_label(ui.visuals().error_fg_color, problem);
                        } else if p.acknowledged() < p.submitted() {
                            ui.monospace("saving…");
                            ui.ctx().request_repaint_after(Duration::from_millis(50));
                        } else if p.has_unsaved_edits() {
                            let save = keys.shortcut(KeyAction::SaveVersion);
                            let tip = format!(
                                "Your edits are kept on disk with the project, but are not a version yet. Click to save a version{}.",
                                if save.is_empty() { String::new() } else { format!(" ({save})") }
                            );
                            if status_chip(ui, Some(crate::theme::pal().warning()), "unsaved edits", &tip) && p.is_writable() {
                                run = Some(chrome::Cmd::SaveVersion);
                            }
                        } else {
                            ui.weak("saved");
                        }
                    }
                    for (problem, note) in [(&self.maps.problem, true), (&self.extension_note, true), (&self.grid.note, false)] {
                        if let Some(text) = problem {
                            ui.separator();
                            let text = egui::RichText::new(text);
                            ui.add(egui::Label::new(if note { text.color(ui.visuals().warn_fg_color) } else { text }).truncate());
                        }
                    }
                });
                if let Some(cmd) = run {
                    self.run(ui.ctx(), cmd);
                }
            });
        });
    }

    /// The texts the status bar draws after the selection, so that the selection's
    /// figures are shown only where all of them still fit. A note is cut short
    /// when it must be, and is counted at a length that keeps it readable.
    fn status_after_selection(&self, keys: &keymap::Keymap) -> Vec<String> {
        const NOTE: usize = 28;
        let mut rest = vec![format!("{} changed", self.grid.image.changed_bytes())];
        rest.extend(self.pause_status().map(|paused| format!("● {paused}")));
        if let Some(p) = &self.project {
            rest.push(format!("● {}", self.tools.checksums.status_text(&self.grid)));
            let linked = self.link.as_ref().and(self.project.as_ref());
            rest.push(linked.and_then(|p| self.compare.live_baseline_label(p)).unwrap_or_else(|| self.compare.baseline_label()));
            rest.push(match &self.project_problem {
                Some(problem) => problem.clone(),
                None if p.acknowledged() < p.submitted() => "saving…".into(),
                None if p.has_unsaved_edits() => "● unsaved edits".into(),
                None => "saved".into(),
            });
        }
        if self.grid.editing {
            rest.push("EDIT (Enter to leave)".into());
        } else {
            let shortcut = keys.shortcut(KeyAction::Help);
            if !shortcut.is_empty() {
                rest.push(format!("Help ({shortcut})"));
            }
        }
        for note in [&self.maps.problem, &self.extension_note, &self.grid.note].into_iter().flatten() {
            rest.push(note.chars().take(NOTE).collect());
        }
        if cfg!(feature = "dev-tools") || self.timing.bench.is_some() {
            rest.push("0".repeat(40));
        }
        rest
    }

    fn map_list(&mut self, ui: &mut egui::Ui) {
        self.maps.window_colour = self.shell.chrome.window_colour;
        self.maps.set_map_providers(self.plugins.map_providers());
        let available = self.project.is_some() && self.plugins.can_detect() && (!self.plugins.is_running() || self.plugins.choosing_scan());
        self.maps.detect_name = available.then(|| self.plugins.detector_name().unwrap_or("all available sources"));
        // Each window keeps its filters. Only an actual change here updates
        // the shared defaults, so idle windows do not keep overwriting them.
        let before = self.maps.controls.clone();
        let revision = self.settings.map_preferences.revision();
        self.maps
            .list_panel(ui, self.project.as_mut(), &mut self.grid, &mut self.settings.map_preferences, |ui| self.plugins.offer_notices(ui));
        let after = &self.maps.controls;
        if after.show_ids != before.show_ids
            || after.view_by != before.view_by
            || after.filters != before.filters
            || revision != self.settings.map_preferences.revision()
        {
            if after.show_ids != before.show_ids {
                self.settings.map_ids = after.show_ids;
            }
            if after.view_by != before.view_by {
                self.settings.map_view_by = after.view_by;
            }
            if after.filters != before.filters {
                self.settings.map_filter.clone_from(&after.filters);
            }
            self.settings.save();
        }
    }

    fn editor_views(&mut self, ui: &mut egui::Ui, chrome_state: &chrome::State, online: bool) {
        // The editing toolbar, under the hex view.
        for cmd in chrome::hex_toolbar(ui, chrome_state) {
            self.run(ui.ctx(), cmd);
        }
        // Compared with a project in another window: the link's bar, above the views.
        if let Some(view) = &mut self.link {
            let mut cmds = Vec::new();
            egui::Panel::top("link-bar").resizable(false).show(ui, |ui| cmds = crate::compare::link::bar(ui, view));
            cmds.extend(crate::compare::link::transfer_box(ui.ctx(), view));
            self.asks.extend(cmds.into_iter().map(windows::Ask::Link));
        }
        self.grid.can_edit_maps = chrome_state.availability.allows(&chrome::Cmd::DefineMap);
        self.grid.advanced.refresh(self.project.as_ref(), &self.settings.map_preferences);
        self.maps.analyser_bar(ui);
        egui::CentralPanel::default().show(ui, |ui| {
            crate::split::show(ui, &mut self.grid, &mut self.plot, self.show_plot, &mut self.split);
        });
        // Online services for the map manager's translation, while signed in.
        self.maps.hosted = self.services().filter(|_| online);
        self.maps.refresh_map_converters(self.plugins.services());
        self.maps.checksum_registry = self.plugins.services().checksum_registry();
        let before = (self.maps.window_pos, self.maps.define_next);
        self.maps.windows(ui.ctx(), self.project.as_mut(), &mut self.grid);
        if (self.maps.window_pos, self.maps.define_next) != before {
            self.settings.map_window_pos = self.maps.window_pos;
            self.settings.map_define_next = self.maps.define_next;
            self.settings.save();
        }
    }

    fn export_dialog(&mut self, ctx: &egui::Context, online: bool) {
        if let Some(ask) = &mut self.tools.export_ask {
            ask.signed_in = online;
            if let Some(project) = &self.project {
                ask.poll_local(project);
            }
            if let (Some(check), Some(project)) = (&mut ask.online, &self.project) {
                check.take_reply(project);
            }
            if let Some(answer) = ask.show(ctx, self.grid.image.len()) {
                if answer == crate::project::formats_io::ExportAction::PreviewLocal {
                    if let Some(project) = self.project.as_ref() {
                        match crate::checksum_ui::ExportChecks::capture(project, self.plugins.providers()) {
                            Ok(checks) if ask.matches(&self.grid, project) && ask.local.as_ref().is_some_and(|c| c.matches(&checks)) => {
                                ask.preview_local(ctx, self.grid.image.data(), checks);
                            }
                            _ => ask.local_preview = Some(Err("Checksum settings or the file changed. Reopen Export.".into())),
                        }
                    }
                    return;
                }
                let ask = self.tools.export_ask.take().unwrap();
                match answer {
                    crate::project::formats_io::ExportAction::Write(base) => self.export_checked(ask, base),
                    crate::project::formats_io::ExportAction::Inspect(at) => self.grid.jump(at),
                    crate::project::formats_io::ExportAction::Cancel | crate::project::formats_io::ExportAction::PreviewLocal => {}
                }
            }
        }
    }

    fn version_dialogs(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.versions.pick_import) {
            self.versions.import_requested = crate::project::versions::pick_import_file(self.plugins.services());
        }
        if let Some(path) = self.versions.import_requested.take() {
            self.start_import(path);
        }
        if self.versions.open {
            self.versions.observe(self.project.as_ref(), &self.application.queue(), &self.grid, &self.tools.checksums);
        }
        self.versions.pending_document_form = self.pending_document_form();
        match self.versions.show(ctx, self.project.as_mut()) {
            Some(crate::project::versions::Effect::Reload) => self.reload_image(),
            Some(crate::project::versions::Effect::ReloadWithProblem(message)) => {
                self.reload_image();
                self.versions.show_problem(message);
            }
            Some(crate::project::versions::Effect::OpenWindow(id)) => {
                if let Some(p) = &self.project {
                    self.asks.push(windows::Ask::OpenVersion(p.root().to_owned(), id));
                }
            }
            Some(crate::project::versions::Effect::CompareWith(side)) => {
                let len = self.grid.image.len();
                if let Some(crate::compare::side::Effect::Open) = self.compare.set_side_b(side, len) {
                    self.open_workspace();
                }
            }
            None => {}
        }
        if std::mem::take(&mut self.versions.attachments_changed)
            && let Some(p) = self.project.as_ref()
        {
            let root = p.root().to_owned();
            self.refresh_recordings(&root);
        }
        if let Some(request) = self.versions.recording.take() {
            self.logs.start(ctx, request);
        }
        if let Some((log, sidecars)) = self.versions.analyse.take() {
            self.maps.open_analyser(Some(&log), Some(sidecars));
            ctx.request_repaint();
        }
        // After the Versions window, so the wizard sits above it.
        self.show_import_wizard(ctx);
        // A file imported as a version is identified too (ONL-1).
        if let (Some(id), Some(project)) = (self.versions.imported.take(), self.project.as_ref()) {
            crate::services::ident::queue_version(&mut self.application.queue_mut(), project, &id);
        }
    }

    fn comparison_dialog(&mut self, ctx: &egui::Context) {
        match self.compare.show(ctx, self.project.as_ref()) {
            Some(crate::compare::side::Effect::Open) => self.open_workspace(),
            Some(crate::compare::side::Effect::Stop) => self.stop_comparing(),
            None => {}
        }
        if let Some(id) = self.compare.link_editor.take() {
            self.compare.open = false;
            self.asks.push(windows::Ask::LinkEditor(id));
        }
        if let Some(root) = self.compare.link_requested.take() {
            self.compare.open = false;
            self.asks.push(windows::Ask::LinkWith(root));
        }
        if let Some(cmd) = self.compare.link_cmd.take() {
            self.asks.push(windows::Ask::Link(cmd));
        }
        if std::mem::take(&mut self.compare.new_window_requested) {
            self.asks.push(windows::Ask::NewWindow(None));
        }
        if std::mem::take(&mut self.compare.maps_requested) {
            self.asks.push(windows::Ask::Link(crate::compare::link::Cmd::Maps));
        }
    }

    fn grid_requests(&mut self, ctx: &egui::Context) {
        // A click on a map's bytes picks it in the map list.
        if let (Some((pack_id, map_id)), Some(p)) = (self.grid.clicked_map.take(), self.project.as_ref()) {
            self.maps.pick(p, &pack_id, &map_id);
            // The hex view and the 2D view read in the map's own cell width and byte order.
            if let Some(m) = p.pack(&pack_id).and_then(|k| k.map(&map_id))
                && self.grid.view.mode != m.storage
            {
                let at = self.grid.cursor;
                self.grid.set_mode(m.storage);
                let (start, w) = (m.address as usize, m.width().max(1));
                self.grid.cursor = (start + at.saturating_sub(start) / w * w).min(self.grid.image.len().saturating_sub(1));
                self.grid.note = Some(format!("{}: {}", m.name, m.storage.label()));
            }
        }
        // A double-click on a map's bytes opens it.
        if let (Some((pack_id, map_id)), Some(p)) = (self.grid.opened_map.take(), self.project.as_ref()) {
            self.maps.pick(p, &pack_id, &map_id);
            self.maps.open_window(&pack_id, &map_id);
        }
        match self.grid.request.take() {
            Some(grid::Request::Change(tab)) => {
                if chrome::Availability::of(self).allows(&chrome::Cmd::Change) {
                    self.tools.change.open(tab, &self.grid);
                }
            }
            Some(grid::Request::Differences) => self.tools.diff_list.toggle(),
            Some(grid::Request::Find) => self.tools.find.open(),
            Some(grid::Request::FindSelection) => {
                if chrome::Availability::of(self).allows(&chrome::Cmd::FindSelection) {
                    self.tools.find.open_on_selection(&mut self.grid);
                }
            }
            Some(grid::Request::DefineMap) => self.run(ctx, chrome::Cmd::DefineMap),
            Some(grid::Request::PreviewSelection) => self.run(ctx, chrome::Cmd::PreviewSelection),
            Some(grid::Request::MapResize { from, start, end }) => {
                if let (Some(l), Some(p)) = (self.grid.map_at(from).cloned(), self.project.as_mut().filter(|p| p.is_writable())) {
                    self.maps.resize_map(p, &l.pack_id, &l.map_id, start, end);
                }
            }
            Some(grid::Request::Map(cmd, at)) => {
                if let (Some(l), Some(p)) = (self.grid.map_at(at).cloned(), self.project.as_ref()) {
                    if cmd == grid::MapCmd::ShowAsMap
                        && let Some(m) = p.pack(&l.pack_id).and_then(|k| k.map(&l.map_id))
                    {
                        self.grid.show_as_map(m);
                    }
                    if p.is_writable() || matches!(cmd, grid::MapCmd::Open | grid::MapCmd::ShowAsMap | grid::MapCmd::Properties) {
                        self.maps.map_command(cmd, p, &l.pack_id, &l.map_id);
                    }
                }
            }
            Some(request) => self.selection_file(request),
            None => {}
        }
        self.collect_map_history();
    }

    fn project_properties(&mut self, ctx: &egui::Context, online: bool) {
        let means = self.identification_means();
        if let Some(project) = &mut self.project
            && let crate::project::props::Outcome::Saved =
                self.tools.props.show(ctx, project, &mut self.application.queue_mut(), online, &means)
        {
            self.source = format!("{}  ·  {}", project.manifest().name, project.root().display());
            if let Some(b) = &mut self.browser {
                b.project_changed(project.root());
            }
        }
    }
}

/// The selection's count and range, with its figures when the bar has room for
/// them beside `rest`, the texts that follow. The hover text always has them.
fn selection_label(ui: &mut egui::Ui, text: String, figures: grid::Figures, rest: &[String]) {
    let full = format!("{text}, {}", figures.line);
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let width = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::WHITE).size().x;
    // Each of them comes after a separator, with the usual space either side of it.
    let gap = 2.0 * ui.spacing().item_spacing.x + 6.0;
    let rest: f32 = rest.iter().map(|text| width(text) + gap).sum();
    let shown = if figures.brief || width(&full) + rest <= ui.available_width() { full } else { text };
    ui.monospace(shown).on_hover_text(figures.hover);
}

/// One clickable state on the status bar: a coloured dot and what it says.
fn status_chip(ui: &mut egui::Ui, dot: Option<egui::Color32>, text: &str, tip: &str) -> bool {
    let mut job = egui::text::LayoutJob::default();
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    if let Some(colour) = dot {
        job.append("● ", 0.0, egui::TextFormat::simple(font.clone(), colour));
    }
    job.append(text, 0.0, egui::TextFormat::simple(font, ui.visuals().text_color()));
    let resp = ui.add(egui::Label::new(job).selectable(false).sense(egui::Sense::click()));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked()
}
