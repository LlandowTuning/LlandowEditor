//! Window commands and process services that live across project changes.

use crate::*;

impl EditorWindow {
    /// The Preferences window and the command palette. Preferences come
    /// first: while it waits for a new key, nothing else acts on keys.
    /// Returns the keys in use for the rest of the frame.
    pub(crate) fn shell(&mut self, ctx: &egui::Context) -> Arc<keymap::Keymap> {
        let prefs = self.shell.prefs.show(ctx, &mut self.settings);
        self.apply_preferences(prefs);
        let keys = keymap::get(ctx);
        if keys.pressed(ctx, KeyAction::Preferences) {
            self.run(ctx, chrome::Cmd::Preferences);
        }
        if keys.pressed(ctx, KeyAction::Palette) {
            self.shell.palette.open();
        }
        if keys.pressed(ctx, KeyAction::SaveVersion) {
            self.run(ctx, chrome::Cmd::SaveVersion);
        }
        if self.shell.palette.open {
            let entries = palette::entries(self);
            if let Some(cmd) = self.shell.palette.show(ctx, &keys, entries) {
                self.run(ctx, cmd);
            }
        }
        self.keep_session(ctx);
        keys
    }

    pub(crate) fn apply_preferences(&mut self, prefs: prefs_ui::Outcome) {
        if let Some(root) = prefs.root {
            self.set_projects_root(root);
        }
        if prefs.imported {
            self.follow_imported_settings();
        }
        if prefs.save {
            self.settings.save();
        }
    }

    /// Keep where the cursor is, for reopening next time: every few seconds
    /// while it moves, and when the window is closing.
    pub(crate) fn keep_session(&mut self, ctx: &egui::Context) {
        let element = self.project.as_ref().map(|p| p.active_element().element_id.as_str());
        if self.session.secondary
            || element.is_none()
            || (self.settings.last_cursor == self.grid.cursor && self.settings.last_element.as_deref() == element)
        {
            return;
        }
        let closing = ctx.input(|i| i.viewport().close_requested());
        if closing || self.session.saved.elapsed() > Duration::from_secs(3) {
            self.settings.last_cursor = self.grid.cursor;
            self.settings.last_element = element.map(str::to_owned);
            self.settings.save();
            self.session.saved = Instant::now();
        }
    }

    /// The online services, when there is an account extension. Calls through
    /// them fail cleanly while it is not online.
    pub(crate) fn services(&self) -> Option<Services> {
        self.application.account().map(|a| a.services())
    }

    /// The account extension's session is open: online work may start.
    pub(crate) fn online(&self) -> bool {
        self.application.account().is_some_and(|a| a.online())
    }

    /// Show a problem where the user is looking: the browser or the start window.
    pub(crate) fn report_problem(&mut self, text: String) {
        if self.screen.browsing()
            && (!self.workspace.enabled || self.workspace.page == crate::workspace::Page::Projects)
            && let Some(b) = &mut self.browser
        {
            b.problem = Some(text);
        } else {
            self.project_problem = Some(text);
        }
    }
}
