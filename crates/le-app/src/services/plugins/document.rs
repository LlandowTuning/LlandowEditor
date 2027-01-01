//! Work that belongs to one open image. Replacing this value drops all
//! receivers, even when an identical file is opened in the same window.
use super::*;

/// A byte edit can depend on a map's address, scale and write permissions.
/// Definition-only offers are diffed against live packs at acceptance.
pub(super) struct RunSource {
    document: DocumentStamp,
    plugins: u64,
    module: Option<String>,
    revision: u64,
    packs: Option<u64>,
}

impl RunSource {
    pub(super) fn capture(
        grid: &HexGrid,
        project: Option<&Project>,
        manager: &PluginManager,
        module: Option<&str>,
        reads_maps: bool,
    ) -> Self {
        Self {
            document: DocumentStamp::capture(grid, project),
            plugins: manager.generation,
            module: module.map(str::to_owned),
            revision: manager.revision_for(module),
            packs: project.filter(|_| reads_maps).map(Project::pack_generation),
        }
    }

    pub(super) fn check(&self, manager: &PluginManager, grid: &HexGrid, project: Option<&Project>) -> Result<(), &'static str> {
        if self.plugins != manager.generation || self.revision != manager.revision_for(self.module.as_deref()) {
            return Err("The plugins or permissions changed. Run the command again.");
        }
        if !self.document.matches(grid, project) {
            return Err("The file has changed since the plugin ran. Run it again.");
        }
        if self.packs.is_some() && self.packs != project.map(Project::pack_generation) {
            return Err("Map definitions changed. Run the command again.");
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct PluginDocument {
    pub(super) running: Option<Running>,
    pub(super) preview: Option<Preview>,
    pub(super) scan: Option<detection::Detection>,
    pub(super) scan_status: Option<(String, Vec<String>)>,
    /// Local results are bound to the document, independent of the account.
    pub(super) saved_table: Option<saved_dtc::Viewer>,
    pub(super) pending_identification: Option<crate::services::ident::IdentificationMaps>,
    pub(super) on_selection: bool,
    #[cfg(test)]
    pub(super) detector_on_selection: bool,
    pub(super) console: Vec<String>,
    pub(super) note: Option<(bool, String)>,
}

impl PluginDocument {
    pub(super) fn is_running(&self) -> bool {
        self.running.is_some() || self.scan.is_some()
    }

    pub(super) fn begin(&mut self, result: Result<Running, String>, selection: bool) {
        match result {
            Err(why) => self.note = Some((false, why)),
            Ok(run) => {
                self.preview = None;
                self.note = None;
                let scope = if selection { " (selection)" } else { "" };
                self.log(format!("▶ {}: {}{scope}", run.plugin_name, run.command.title));
                self.running = Some(run);
            }
        }
    }

    pub(super) fn log(&mut self, message: String) {
        self.console.push(message);
        self.trim_console();
    }

    pub(super) fn trim_console(&mut self) {
        self.console.drain(..self.console.len().saturating_sub(CONSOLE_LINES));
    }

    pub(super) fn stop(&mut self) {
        if self.running.take().is_some() {
            self.log("  Stopped at your request.".into());
            self.note = Some((false, "Stopped at your request.".into()));
        }
    }

    /// Only the manual run and its preview share this slot. None denotes
    /// the extension detector, which may disappear independently of a scan.
    pub(super) fn discard_manual(&mut self, module: Option<&str>) {
        if self.running.as_ref().is_some_and(|r| r.source.module.as_deref() == module) {
            self.running = None;
        }
        if self.preview.as_ref().is_some_and(|p| p.source.module.as_deref() == module) {
            self.preview = None;
        }
    }

    pub(super) fn invalidate_scan(&mut self) {
        if self.scan.take().is_some() {
            self.scan_status = Some(("Scan stopped because the available plugins changed.".into(), Vec::new()));
        }
    }

    /// Returns true only when a fresh proposal needs to be revealed.
    pub(super) fn poll(&mut self, manager: &PluginManager, grid: &HexGrid, project: Option<&Project>) -> bool {
        let Some(run) = &self.running else { return false };
        if let Err(reason) = run.source.check(manager, grid, project) {
            self.running = None;
            self.note = Some((false, reason.into()));
            return false;
        }
        let Some(answer) = run.result() else { return false };
        let run = self.running.take().expect("received a manual reply");
        match answer {
            Err(error) => {
                self.log(format!("  {error}"));
                self.note = Some((false, error));
            }
            Ok(out) => {
                let preview = run.into_preview(out, grid, project, &mut self.console);
                self.trim_console();
                if preview.is_empty() {
                    self.note = Some((true, format!("{} proposed nothing ({}).", preview.label, preview.stats)));
                } else {
                    self.preview = Some(preview);
                    return true;
                }
            }
        }
        false
    }
}
