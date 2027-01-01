//! The local report viewer has no provider, sign-in or scan dependency.
use super::*;
use le_ui::dialog;
use serde_json::Value;

pub(super) struct Viewer {
    document: DocumentStamp,
    result: Result<Option<Value>, String>,
}

impl PluginsWindow {
    pub(crate) fn view_saved_table(&mut self, grid: &HexGrid, project: Option<&Project>) {
        if !self.locked
            && !self.is_running()
            && let Some(project) = project
        {
            self.document.open_saved_table(grid, project);
        }
    }
}

impl PluginDocument {
    pub(super) fn open_saved_table(&mut self, grid: &HexGrid, project: &Project) {
        if grid.element_index == project.active_index() {
            self.saved_table = Some(Viewer {
                document: DocumentStamp::capture(grid, Some(project)),
                result: project.diagnostic_table(grid.image.data()).map_err(|e| e.to_string()),
            });
        }
    }

    pub(super) fn saved_table_window(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>) {
        let Some(view) = &self.saved_table else { return };
        let Some(project) = project.filter(|p| grid.element_index == p.active_index() && view.document.matches(grid, Some(p))) else {
            self.saved_table = None;
            return;
        };
        let modal = dialog::modal(ctx, egui::Id::unique(("saved-diagnostics", ctx.viewport_id()))).show(ctx, |ui| {
            let size = ctx.content_rect().size();
            ui.set_width((size.x - 72.).clamp(260., 900.));
            dialog::heading(ui, "Saved DTC table");
            ui.weak(format!("{} · {} bytes", project.active_element().name, grid.image.len()));
            match &view.result {
                Ok(Some(tables)) => review_scan::identification::ready_table(ui, tables, size.y),
                Ok(None) => {
                    ui.label("No DTC table is saved for this memory and these exact bytes.");
                    ui.weak("Open a version you have already scanned, or use Find maps to identify this image.");
                }
                Err(reason) => {
                    ui.colored_label(ui.visuals().error_fg_color, format!("Could not open the saved DTC table. {reason}"));
                }
            }
            let mut close = false;
            dialog::actions(ui, |ui| close = dialog::secondary(ui, "Close", true).clicked());
            close
        });
        if modal.inner || modal.should_close() {
            self.saved_table = None;
        }
    }
}
