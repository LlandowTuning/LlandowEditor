//! Closing the program while a WinOLS import is under way asks first, as it
//! asks about unsaved work. The files without a result would stay not
//! imported, so the program closes only once the user has said so and the
//! files that are under way have stopped: none is left half saved.
use super::*;
use le_ui::dialog;

/// How far the question about a running import has got.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Leaving {
    #[default]
    No,
    /// The question is open.
    Asked,
    /// The user said to stop and close: the files under way are stopping.
    Stopping,
}

pub(super) fn question(unfinished: usize) -> String {
    let files = if unfinished == 1 { "1 file is".to_owned() } else { format!("{unfinished} files are") };
    format!("An import is running: {files} not yet imported. Stop it and close?")
}

impl Windows {
    /// Runs before anything acts on a wish to close the program.
    pub(super) fn ask_about_running_import(&mut self, ctx: &egui::Context) {
        let mut unfinished = None;
        for app in std::iter::once(&mut self.first).chain(self.others.iter_mut().map(|o| &mut o.app)) {
            if let Some(job) = &mut app.tools.ols_import {
                // A window that is covered does not follow its import: look here too.
                job.pump();
                if let Some(n) = job.unfinished() {
                    unfinished = Some(unfinished.unwrap_or(0) + n);
                }
            }
        }
        let Some(unfinished) = unfinished else {
            // Nothing is under way, or nothing any more.
            if std::mem::take(&mut self.leaving) == Leaving::Stopping {
                self.exit_requested = true;
                ctx.request_repaint();
            }
            return;
        };
        let root_close = ctx.input(|i| i.viewport().close_requested());
        // The Workspace's own close button only minimises it while editors are open.
        let minimises = self.first.workspace.enabled && !self.others.is_empty();
        if self.exit_requested || (root_close && !minimises) {
            // Nothing closes before the answer.
            self.exit_requested = false;
            if root_close {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
            if self.leaving == Leaving::No {
                self.leaving = Leaving::Asked;
                // The wish may have come from an editor's window.
                self.focus_editor(ctx, 0);
            }
        }
        if self.leaving == Leaving::No {
            return;
        }
        let stopping = self.leaving == Leaving::Stopping;
        let (mut stop, mut cancel) = (false, false);
        let modal = dialog::modal(ctx, egui::Id::unique("close-running-import")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 56.).clamp(220., 460.));
            ui.spacing_mut().item_spacing.y = 8.;
            if stopping {
                ui.heading("Stopping the import");
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("The program closes when the files that are under way have stopped.");
                });
                dialog::actions(ui, |ui| cancel = dialog::secondary(ui, "Keep open", true).clicked());
            } else {
                ui.heading("Close while an import is running?");
                ui.label(question(unfinished));
                ui.weak("Projects that are already imported are kept. Import the same files again later to get the rest.");
                dialog::actions(ui, |ui| {
                    cancel = dialog::secondary(ui, "Cancel", true).clicked();
                    stop = dialog::danger(ui, "Stop and close", true).clicked();
                });
            }
        });
        if cancel || modal.should_close() {
            self.leaving = Leaving::No;
        } else if stop {
            for app in std::iter::once(&mut self.first).chain(self.others.iter_mut().map(|o| &mut o.app)) {
                if let Some(job) = &mut app.tools.ols_import {
                    job.stop();
                }
            }
            self.leaving = Leaving::Stopping;
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests;
