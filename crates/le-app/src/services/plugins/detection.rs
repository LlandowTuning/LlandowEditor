//! One document-scoped scan. Queue available providers, then hand the whole
//! set of new definitions to the editor as a single undoable operation.
use super::*;
use crate::services::ident;
use crate::{chrome::icon, kit, theme::pal};
use le_services::{Services, identify::Outcome};
use le_ui::dialog;

pub(super) struct Detection {
    source: RunSource,
    approval: Option<approval::Approval>,
    started: bool,
    review: review_scan::Review,
    sources: Vec<DetectOption>,
    current: usize,
    run: Option<Running>,
    identifying: Option<ident::MapLookup>,
    /// Bind the report to its registered detector before advancing the queue.
    identity: Option<(String, Outcome)>,
    visible: bool,
    changes: Vec<PackChange>,
    invalid: BTreeSet<String>,
    failed: bool,
    problems: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Search<'a> {
    Provider(&'a str),
    All,
    Structural,
    Cursor,
}

impl DetectOption {
    fn destination(&self, manager: &PluginManager) -> Option<(String, Command)> {
        let (mut id, command) = if let Some(key) = &self.command {
            let (_, manifest) = key.resolve(manager)?;
            (key.id.clone(), manifest.command(&key.command)?.clone())
        } else {
            let (_, detector) = manager.services.detectors().iter().find(|(p, _)| p.id == self.id)?;
            (self.id.clone(), detector_command(&detector.info()))
        };
        let reserved = command
            .pack
            .as_deref()
            .is_some_and(|key| [ident::MapGroup::Confirmed, ident::MapGroup::Potential].iter().any(|g| g.owner() == key.trim()));
        let collision = self.command.is_some() && manager.services.detectors().iter().any(|(info, d)| info.id == id || d.info().id == id);
        if reserved || collision {
            id = format!("{}:{id}", if self.command.is_some() { "plugin" } else { "detector" });
        }
        Some((id, command))
    }

    fn owns(&self, manager: &PluginManager, owner: &str) -> bool {
        if self.identification
            && [ident::MapGroup::Confirmed, ident::MapGroup::Potential].iter().any(|g| owner == format!("{}:{}", self.id, g.owner()))
        {
            return true;
        }
        self.destination(manager).is_some_and(|(id, cmd)| le_ext::proposals::owner_key(&id, &cmd) == owner)
    }
}

impl Detection {
    fn new(grid: &HexGrid, project: &Project, manager: &PluginManager) -> Self {
        Self {
            approval: None,
            started: false,
            review: Default::default(),
            source: RunSource::capture(grid, Some(project), manager, None, true),
            sources: Vec::new(),
            current: 0,
            run: None,
            identifying: None,
            identity: None,
            visible: true,
            changes: Vec::new(),
            invalid: BTreeSet::new(),
            failed: false,
            problems: Vec::new(),
        }
    }

    fn valid(&self, grid: &HexGrid, project: &Project, manager: &PluginManager) -> bool {
        project.is_writable()
            && grid.element_index == project.active_index()
            && self.approval.as_ref().is_none_or(|a| !self.started || a.unchanged(grid))
            && self.source.check(manager, grid, Some(project)).is_ok()
            && self.sources.iter().filter_map(|s| s.command.as_ref()).all(|key| manager.scan_command_valid(key))
    }

    /// A failed command invalidates the whole snapshot, including another
    /// command which contributes to the same provider pack.
    fn fail_source(&mut self, key: String, message: String) {
        self.failed = true;
        self.problems.push(message);
        self.changes.retain(|c| c.after.as_ref().and_then(|p| p.owner.as_ref()) != Some(&key));
        self.invalid.insert(key);
    }

    fn stage(&mut self, project: &Project, grid: &HexGrid, id: &str, name: &str, command: &Command, out: RunOutput) {
        let key = le_ext::proposals::owner_key(id, command);
        if self.invalid.contains(&key) {
            return;
        }
        if !out.bytes.is_empty() || !out.values.is_empty() {
            self.fail_source(key, format!("{name} proposed byte edits and was skipped."));
            return;
        }
        let element = project.active_element().element_id.as_str();
        let (mut maps, rejected) = le_ext::proposals::detected_definitions(&out, element, &grid.image, id);
        self.problems.extend(out.log);
        if !rejected.is_empty() || maps.len() != out.maps.len() {
            self.fail_source(key, format!("{name} returned invalid definitions. The pack was left unchanged."));
            self.problems.extend(rejected);
            return;
        }
        // Match only a stable owner. Similar titles, legacy unowned packs
        // and definitions belonging to other memories are never replaced.
        let source = &self.sources[self.current];
        let existing = self.changes.iter().position(|c| c.after.as_ref().and_then(|p| p.owner.as_ref()) == Some(&key));
        let change = if let Some(i) = existing {
            &mut self.changes[i]
        } else {
            let mut matches = project.pack_list().map(|(p, _)| p).filter(|p| p.owner.as_ref() == Some(&key));
            let before = matches.next();
            if matches.next().is_some() || before.is_some_and(|p| p.origin != le_core::maps::Origin::Scan) {
                self.fail_source(key, format!("{name} has an ambiguous pack owner."));
                return;
            }
            let mut after = before.cloned().unwrap_or_else(|| Pack::new(&source.pack, le_core::maps::Origin::Scan));
            after.owner = Some(key);
            after.name = ident::MapGroup::group_of(&after).map_or_else(|| source.pack.clone(), |group| group.title().to_owned());
            // Reconcile hidden rows after all commands for this pack have
            // returned, before displaying or comparing the complete result.
            after.dismissed.clear();
            if !self.approval.as_ref().is_some_and(approval::Approval::targeted) {
                after.maps.retain(|m| m.element_id != element);
            }
            self.changes.push(PackChange { pack_id: after.pack_id.clone(), before: before.cloned(), after: Some(after) });
            self.changes.last_mut().unwrap()
        };
        let after = change.after.as_mut().unwrap();
        if self.approval.as_ref().is_some_and(approval::Approval::targeted)
            && let Some(before) = &change.before
        {
            // A cursor/range search replaces only old rows at the addresses
            // returned by this command. Keep other commands' new rows.
            let addresses: BTreeSet<_> = maps.iter().map(|m| m.address).collect();
            let replaced: BTreeSet<_> =
                before.maps.iter().filter(|m| m.element_id == element && addresses.contains(&m.address)).map(|m| &m.map_id).collect();
            after.maps.retain(|m| !replaced.contains(&m.map_id));
        }
        let confirmed = ident::MapGroup::group_of(after) == Some(ident::MapGroup::Confirmed);
        for m in &mut maps {
            m.potential = !confirmed;
        }
        after.maps.extend(maps);
    }

    fn remove_unchanged(&mut self) {
        self.changes.retain_mut(|change| {
            if let (Some(previous), Some(next)) = (&change.before, &mut change.after)
                && next.dismissed.is_empty()
            {
                next.preserve_hidden(previous);
            }
            change.before != change.after && (change.before.is_some() || change.after.as_ref().is_some_and(|p| !p.maps.is_empty()))
        });
    }

    fn stage_identification(
        &mut self,
        manager: &PluginManager,
        grid: &HexGrid,
        project: &Project,
        services: &Services,
        offers: ident::IdentificationMaps,
        cached: bool,
    ) {
        let element = &project.active_element().element_id;
        if offers.element.as_ref().is_some_and(|id| id != element) || le_core::project::fsio::sha256_hex(grid.image.data()) != offers.sha256
        {
            self.problems.push("Identification belongs to a different image or memory.".into());
            return;
        }
        let detectors = manager.services.ready_detectors();
        let current = self.current;
        for (offer, group) in offers.offers {
            let Some((id, output)) = services.take_identification_maps_for(&offer, &offers.sha256, element) else {
                self.problems.push("Map proposals have expired or are no longer available.".into());
                continue;
            };
            let Some((_, detector)) = detectors
                .ready
                .iter()
                .find(|(info, d)| info.source == le_services::ProviderSource::Extension && info.id == id && d.uses_network())
            else {
                continue;
            };
            let Some(index) = self.sources.iter().position(|s| s.command.is_none() && s.id == id) else { continue };
            if !cached && index != current {
                self.problems.push("Map proposals came from another detector.".into());
                continue;
            }
            self.current = index;
            let info = detector.info();
            let mut command = detector_command(&info);
            if let Some(group) = group {
                command.pack = Some(group.owner().to_owned());
            }
            self.stage(project, grid, id, info.name, &command, run_output(output, std::time::Duration::ZERO));
        }
        self.current = current;
    }

    fn start_next(&mut self, plugins: &PluginManager, ctx: &egui::Context, grid: &HexGrid, project: &Project, combined: Option<&Services>) {
        while let Some(source) = self.sources.get(self.current) {
            if source.command.is_none() && source.identification {
                let Some(services) = combined.filter(|s| s.identification_detector_id() == Some(source.id.as_str())) else {
                    self.failed = true;
                    self.problems.push(format!("{} is unavailable.", source.name));
                    self.current += 1;
                    continue;
                };
                // Only explicit Find maps or Retry actions enter this queue.
                self.identifying = Some(ident::Running::with_maps(
                    services.clone(),
                    project.active_element().element_id.clone(),
                    grid.image.data().to_vec(),
                    self.started,
                    ctx,
                ));
                break;
            }
            match plugins.launch_scan(ctx, grid, project, source, self.approval.as_ref()) {
                Ok(run) => {
                    self.run = Some(run);
                    break;
                }
                Err(e) => {
                    let message = format!("{} — {e}", source.pack);
                    if let Some((id, command)) = source.destination(plugins) {
                        self.fail_source(le_ext::proposals::owner_key(&id, &command), message);
                    } else {
                        self.failed = true;
                        self.problems.push(message);
                    }
                }
            }
            self.current += 1;
        }
        ctx.request_repaint();
    }

    /// The bar measures completed sources. A spinner shows ongoing work
    /// even when a provider cannot report a percentage.
    fn progress(&mut self, ctx: &egui::Context) -> bool {
        if !self.visible {
            return false;
        }
        let source = &self.sources[self.current];
        let total = self.sources.len();
        let mut stop = false;
        let mut hide = false;
        dialog::window(ctx, "Detecting maps")
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .open(&mut self.visible)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 48.).clamp(240., 432.));
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(16.).color(pal().accent));
                    ui.strong(format!("Scanning source {} of {total}", self.current + 1));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.weak(if source.online { "Online" } else { "Local" });
                    });
                });
                ui.add_space(6.);
                ui.add(
                    egui::ProgressBar::new(self.current as f32 / total as f32)
                        .desired_width(ui.available_width())
                        .desired_height(10.)
                        .fill(pal().accent),
                );
                ui.add_space(4.);
                ui.add(egui::Label::new(&source.name).truncate()).on_hover_text(&source.label);
                dialog::actions(ui, |ui| {
                    hide = dialog::secondary(ui, "Hide", true).on_hover_text("Continue scanning in the background").clicked();
                    stop = dialog::danger(ui, "Stop scan", true).on_hover_text("Discard results and skip the remaining sources").clicked();
                });
            });
        self.visible &= !hide;
        stop
    }
}

impl PluginsWindow {
    pub(crate) fn queue_identification_maps(&mut self, answer: &le_services::identify::Outcome) {
        if let Some(offer) = ident::map_offers(answer) {
            self.document.pending_identification = Some(offer);
        }
    }

    pub(crate) fn has_pending_maps(&self) -> bool {
        self.document.pending_identification.is_some()
    }

    // Called after the account's providers have been registered. No scan starts here.
    pub(crate) fn review_identification_maps(&mut self, grid: &HexGrid, project: &Project, services: &le_services::Services) {
        if self.locked || self.is_running() {
            return;
        }
        let Some(offers) = self.document.pending_identification.take() else { return };
        // A reader, a modified copy or a different memory must leave the
        // single-use answer available to the matching writer.
        if !project.is_writable() || grid.element_index != project.active_index() {
            return;
        }
        let mut scan = Detection::new(grid, project, &self.manager);
        scan.sources = self.detect_options();
        if scan.sources.is_empty() {
            return;
        }
        scan.started = true; // Already supplied with identification. Never trigger a scan here.
        scan.stage_identification(&self.manager, grid, project, services, offers, true);
        scan.remove_unchanged();
        if !scan.changes.is_empty() {
            self.document.scan = Some(scan);
        }
    }

    pub(crate) fn choosing_scan(&self) -> bool {
        self.document.scan.as_ref().is_some_and(|s| !s.started && s.approval.is_some())
    }

    /// A normal search runs every available provider once. Configured scans
    /// are separate commands and never submit to unrelated providers.
    pub fn want_detect(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>) {
        self.request_scan(ctx, grid, project, Search::All);
    }

    pub(crate) fn want_cursor_scan(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>) {
        self.request_scan(ctx, grid, project, Search::Cursor);
    }

    pub(crate) fn want_structural_scan(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>) {
        self.request_scan(ctx, grid, project, Search::Structural);
    }

    pub(crate) fn resync(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>, owner: &str) {
        if project.is_some_and(|p| {
            p.pack_list().any(|(pack, _)| pack.origin == le_core::maps::Origin::Scan && pack.owner.as_deref() == Some(owner))
        }) {
            self.request_scan(ctx, grid, project, Search::Provider(owner));
        }
    }

    fn request_scan(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>, search: Search) {
        let Some(project) = project.filter(|p| p.is_writable()) else { return };
        if grid.element_index != project.active_index() || self.locked || self.document.running.is_some() {
            return;
        }
        if let Some(scan) = &mut self.document.scan {
            scan.visible = true;
            return;
        }
        let mut scan = Detection::new(grid, project, &self.manager);
        scan.sources = self.detect_options();
        let providers = self.manager.services.ready_detectors();
        if let Search::Provider(owner) = search {
            scan.sources.retain(|s| s.owns(&self.manager, owner));
        } else if search == Search::All {
            scan.problems.extend(providers.skipped.iter().map(|s| s.message()));
            // Identify last so the two map sets and DTC table are available
            // together when the review opens. Retrying never repeats other jobs.
            scan.sources.sort_by_key(|s| s.identification);
        } else {
            let native = providers.ready.into_iter().find(|(_, d)| {
                d.supports_selection() && !d.requires_identification() && (search != Search::Cursor || d.cursor_defaults().is_some())
            });
            // The native provider comes first in the list, so it stays the one
            // the sheet opens with. A plugin detector command searches a
            // selection only, so the cursor scan does not offer one.
            scan.sources.retain(|s| match &s.command {
                None => native.as_ref().is_some_and(|(info, _)| info.id == s.id),
                Some(_) => search == Search::Structural && s.selection,
            });
            let Some(first) = scan.sources.first() else {
                self.document.scan_status = Some(("No provider supports this search.".into(), vec![]));
                return;
            };
            let mut params = approval::defaults(&self.manager, first);
            if search == Search::Cursor
                && let Some((_, provider)) = &native
            {
                params.extend(provider.cursor_defaults().unwrap_or_default());
            }
            scan.approval = Some(approval::Approval::new(grid, params, grid.has_selection(), ctx.cumulative_frame_nr()));
        }
        if scan.sources.is_empty() {
            self.document.scan_status = Some(("No map providers are ready.".into(), scan.problems));
            return;
        }
        self.document.scan_status = None;
        ctx.request_repaint();
        self.document.scan = Some(scan);
    }

    pub(crate) fn report_save_failure(&mut self, grid: &mut HexGrid) {
        let message = "Map changes could not be saved.";
        self.document.scan_status = Some((message.into(), Vec::new()));
        grid.note = Some(message.into());
    }
}

impl PluginDocument {
    pub(super) fn scan_notice(&mut self, ui: &mut egui::Ui) {
        if let Some(scan) = &mut self.scan {
            // A permission form and a completed review are both idle.
            if !scan.visible && (scan.run.is_some() || scan.identifying.is_some()) {
                ui.horizontal_wrapped(|ui| {
                    ui.spinner();
                    if ui.link("Show scan progress").clicked() {
                        scan.visible = true;
                    }
                });
            }
        } else if let Some((summary, problems)) = &self.scan_status {
            let dismiss = ui
                .horizontal(|ui| {
                    let space = ui.available_width() - 32.;
                    if problems.is_empty() {
                        ui.add(egui::Label::new(summary).truncate()).on_hover_text(summary);
                    } else {
                        let link = ui.add_sized([space.max(48.), 22.], egui::Button::new("Scan details").frame(false));
                        egui::Popup::menu(&link).show(|ui| {
                            ui.set_width((ui.ctx().content_rect().width() - 70.).clamp(166., 360.));
                            dialog::heading(ui, summary);
                            egui::ScrollArea::vertical().max_height(180.).show(ui, |ui| {
                                for message in problems {
                                    ui.add(egui::Label::new(message).wrap());
                                }
                            });
                        });
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        kit::icon_button(ui, icon::CLOSE, "Dismiss scan report", true, false).clicked()
                    })
                    .inner
                })
                .inner;
            if dismiss {
                self.scan_status = None;
            }
        }
    }

    pub(super) fn detection_window(
        &mut self,
        manager: &PluginManager,
        ctx: &egui::Context,
        grid: &mut HexGrid,
        project: Option<&mut Project>,
        combined: Option<Services>,
    ) -> Option<Definitions> {
        let mut scan = self.scan.take()?;
        let project = project?;
        let stopped = if !scan.valid(grid, project, manager) {
            Some("Scan stopped because the file, maps or plugins changed.")
        } else if (scan.identifying.is_some() || scan.identity.is_some()) && combined.is_none() {
            Some("Identification stopped because the account is no longer available.")
        } else if (scan.run.is_some() || scan.identifying.is_some()) && scan.progress(ctx) {
            Some("Scan stopped. No maps were imported.")
        } else {
            None
        };
        if let Some(reason) = stopped {
            self.scan_status = Some((reason.into(), Vec::new()));
            grid.note = Some(reason.into());
            ctx.request_repaint();
            return None;
        }
        if !scan.started {
            if let Some(form) = scan.approval.as_mut() {
                match form.show(ctx, grid, project, manager, &scan.sources) {
                    approval::Action::Unavailable => {
                        grid.note = Some("The provider changed. Reopen Structural scan.".into());
                        return None;
                    }
                    approval::Action::Cancel => return None,
                    approval::Action::Wait => {
                        self.scan = Some(scan);
                        return None;
                    }
                    // Only the detector the sheet shows runs.
                    approval::Action::Start(chosen) => scan.sources = vec![scan.sources.swap_remove(chosen)],
                }
            }
            scan.started = true;
            scan.start_next(manager, ctx, grid, project, combined.as_ref());
        }
        if let Some(lookup) = scan.identifying.take() {
            let ident::Poll::Done(outcome) = lookup.poll() else {
                scan.identifying = Some(lookup);
                self.scan = Some(scan);
                ctx.request_repaint_after(std::time::Duration::from_millis(80));
                return None;
            };
            let element = &project.active_element().element_id;
            if let Some(raw) = ident::reply(&outcome)
                && (raw["elementId"] != *element || raw["sha256"] != le_core::project::fsio::sha256_hex(grid.image.data()))
            {
                scan.failed = true;
                scan.problems.push("The identification does not match the current image or memory.".into());
            } else {
                if let Some(offers) = ident::map_offers(&outcome) {
                    scan.stage_identification(manager, grid, project, combined.as_ref()?, offers, false);
                }
                // A validated, ready group with zero records has no single-use
                // offer ID. Missing or unavailable groups are not a deletion.
                if let Some(raw) = ident::reply(&outcome)
                    && let Some(groups) = raw["mapOffers"].as_array()
                    && let Some((info, detector)) = manager
                        .services
                        .ready_detectors()
                        .ready
                        .into_iter()
                        .find(|(info, d)| info.id == scan.sources[scan.current].id && d.requires_identification())
                {
                    for (kind, state, group) in
                        [("confirmed", "identified", ident::MapGroup::Confirmed), ("potential", "possible", ident::MapGroup::Potential)]
                    {
                        let mut entries = groups.iter().filter(|row| row["kind"] == kind);
                        if raw["mapSetStates"][state] == "ready"
                            && let Some(row) = entries.next()
                            && row["count"].as_u64() == Some(0)
                            && row.get("id").is_none()
                            && entries.next().is_none()
                        {
                            let mut command = detector_command(&detector.info());
                            command.pack = Some(group.owner().into());
                            scan.stage(project, grid, &info.id, detector.info().name, &command, RunOutput::default());
                        }
                    }
                }
                scan.identity = Some((scan.sources[scan.current].id.clone(), outcome));
            }
            scan.current += 1;
            scan.start_next(manager, ctx, grid, project, combined.as_ref());
        }
        if let Some(run) = scan.run.take() {
            let Some(answer) = run.result() else {
                scan.run = Some(run);
                self.scan = Some(scan);
                ctx.request_repaint_after(std::time::Duration::from_millis(80));
                return None;
            };
            match answer {
                Ok(out) => {
                    let source = &scan.sources[scan.current];
                    let (id, _) = source.destination(manager)?;
                    scan.stage(project, grid, &id, &run.plugin_name, &run.command, out);
                }
                Err(e) => {
                    let source = &scan.sources[scan.current];
                    let (id, command) = source.destination(manager)?;
                    scan.fail_source(le_ext::proposals::owner_key(&id, &command), format!("{} — {e}", source.pack));
                }
            }
            scan.current += 1;
            scan.start_next(manager, ctx, grid, project, combined.as_ref());
            if scan.run.is_some() || scan.identifying.is_some() {
                self.scan = Some(scan);
                return None;
            }
        }
        if !scan.review.prepared {
            scan.remove_unchanged();
        }
        if !scan.changes.is_empty() || scan.identity.is_some() {
            scan.review.prepare(&scan.changes, project, grid.image.data(), scan.identity.as_ref());
            match scan.review.show(ctx, &scan.problems, scan.identity.as_ref().map(|(_, answer)| answer)) {
                review_scan::Decision::Wait => {
                    self.scan = Some(scan);
                    return None;
                }
                review_scan::Decision::Cancel => {
                    grid.note = Some(scan.review.close_note().into());
                    return None;
                }
                review_scan::Decision::Retry => {
                    let id = combined.as_ref()?.identification_detector_id()?;
                    let i = scan.sources.iter().position(|s| s.identification && s.id == id)?;
                    scan.changes.retain(|c| c.after.as_ref().is_some_and(|p| ident::MapGroup::group_of(p).is_none()));
                    scan.current = i;
                    scan.review.retry();
                    scan.identity = None;
                    scan.visible = true;
                    scan.start_next(manager, ctx, grid, project, combined.as_ref());
                    self.scan = Some(scan);
                    ctx.request_repaint();
                    return None;
                }
                review_scan::Decision::Add => {}
            }
        }
        let n = scan.changes.len();
        let count = format!("{n} map pack{}", if n == 1 { "" } else { "s" });
        let message = if scan.failed && n == 0 {
            "Scan failed. See scan details.".into()
        } else if n == 0 {
            "Map packs are up to date.".into()
        } else {
            format!("Synced {count}.")
        };
        grid.note = Some(message.clone());
        self.scan_status = (!scan.problems.is_empty()).then(|| (message, std::mem::take(&mut scan.problems)));
        ctx.request_repaint();
        (n > 0).then(|| Definitions { label: format!("Sync {count}"), changes: std::mem::take(&mut scan.changes) })
    }
}

impl PluginManager {
    fn launch_scan(
        &self,
        ctx: &egui::Context,
        grid: &HexGrid,
        project: &Project,
        option: &DetectOption,
        form: Option<&approval::Approval>,
    ) -> Result<Running, String> {
        if let Some(key) = &option.command {
            let Some(form) = form else { return self.launch_detector_command(ctx, key, grid, project) };
            // Find maps is the whole-file search of a plugin detector. The sheet only sends a selection.
            if !form.selection || !form.unchanged(grid) {
                return Err("Selection changed or unsupported.".into());
            }
            return self.launch_detector_on_selection(ctx, key, form.typed(), grid, project);
        }
        let (_, detector) = self
            .services
            .ready_detectors()
            .ready
            .into_iter()
            .find(|(info, d)| info.id == option.id && !d.requires_identification() && option.online == d.uses_network())
            .ok_or("This detector is no longer available.")?;
        let (params, selection) = if let Some(form) = form {
            if !form.unchanged(grid) || (form.selection && !detector.supports_selection()) {
                return Err("Selection changed or unsupported.".into());
            }
            (form.scan_settings(detector.as_ref()), form.selection)
        } else {
            (default_params(&detector.info()), false)
        };
        self.detector_run(ctx, grid, Some(project), detector, params, selection)
    }
}
