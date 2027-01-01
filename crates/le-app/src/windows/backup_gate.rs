//! The library backup's part of every frame, and of closing the editor.
//!
//! The backup itself lives with the settings window (`backup_ui`). Here it is
//! given its turn in the main window, and asked before the editor closes: when
//! a backup is due as it closes, or a backup, check or restore is still
//! running, the close waits for it and then goes on by itself. The user can
//! stop the job and close, or keep working.

use eframe::egui::{self, ViewportCommand};

use super::Windows;

impl Windows {
    pub(super) fn backup_frame(&mut self, ctx: &egui::Context) {
        let root_close = ctx.input(|i| i.viewport().close_requested());
        // The whole editor is on its way out: Exit, or the last window's close button.
        let mut leaving = self.first.workspace.enabled && (self.exit_requested || (root_close && self.others.is_empty()));
        // The close writes each open project's pending edits only after its own
        // prompts. A backup that runs first would miss them, so they are
        // written here, as the close does it. Where that fails the close shows
        // the problem and stops by itself: no backup is started for it.
        if leaving && self.first.shell.prefs.backup.backs_up_at_close(&self.first.settings) {
            let mut written = self.first.flush_document();
            for index in 0..self.others.len() {
                let id = self.others[index].id;
                written &= self.acquire(id) && self.others[index].app.flush_document();
                self.park(id);
            }
            leaving = written;
        }
        let first = &mut self.first;
        let out = first.shell.prefs.backup.frame(ctx, &mut first.settings, leaving);
        if out.hold {
            // Before any prompt of the close itself, so nothing of it is half done.
            self.exit_requested = false;
            if root_close {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
            // The wait is shown in the main window: bring it up.
            self.focus_editor(ctx, 0);
        }
        if out.exit {
            self.exit_requested = true;
            ctx.request_repaint();
        }
        if out.refresh
            && let Some(browser) = &mut self.first.browser
        {
            browser.refresh();
        }
        if let Some(text) = out.remind {
            self.first.report_problem(text);
        }
    }
}
