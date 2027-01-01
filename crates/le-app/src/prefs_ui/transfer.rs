//! "Export settings…" and "Import settings…" on the General page of
//! Preferences, and the window that shows what an import would change and
//! asks before it does. The file itself is `crate::app::settings::transfer`.

use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use le_ui::dialog;

use crate::app::settings::transfer::{self, Changes};
use crate::app::settings::{self, Settings};
use crate::colours_ui::{FileOp, PickFile};

pub(super) struct Transfer {
    pick: PickFile,
    /// The folder of the settings file, where the backup before an import goes.
    folder: Option<PathBuf>,
    /// The last file exported to or imported from.
    last: Option<PathBuf>,
    /// A file that was read, waiting for the user to confirm.
    review: Option<Review>,
    /// What the last export or import did (ok, text).
    note: Option<(bool, String)>,
}

struct Review {
    path: PathBuf,
    file: transfer::File,
    changes: Changes,
}

impl Default for Transfer {
    fn default() -> Self {
        // Tests never touch the real settings folder.
        let folder = if cfg!(test) { None } else { settings::config_dir() };
        Self { pick: Box::new(system_dialog), folder, last: None, review: None, note: None }
    }
}

fn system_dialog(op: FileOp, last: Option<&Path>) -> Option<PathBuf> {
    let mut d = rfd::FileDialog::new().add_filter("Settings", &["json"]);
    if let Some(dir) = last.and_then(Path::parent) {
        d = d.set_directory(dir);
    }
    match op {
        FileOp::Export => d.set_title("Export settings").set_file_name("LlandowEditor settings.json").save_file(),
        FileOp::Import => d.set_title("Import settings").pick_file(),
    }
}

/// "1 shortcut changes", "3 shortcuts change".
fn counted(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

/// What the import would change, a line each.
fn summary(c: &Changes) -> Vec<String> {
    let mut lines = Vec::new();
    if c.preferences > 0 {
        lines.push(counted(c.preferences, "preference changes", "preferences change"));
    }
    if c.shortcuts > 0 {
        lines.push(counted(c.shortcuts, "shortcut changes", "shortcuts change"));
    }
    if c.colours {
        lines.push("The theme or the colours change".into());
    }
    lines
}

/// What the file holds that is not used as it stands, a line each.
fn left_out(c: &Changes) -> Vec<String> {
    let mut lines = Vec::new();
    if c.not_taken > 0 {
        lines.push(counted(
            c.not_taken,
            "entry in the file is not a preference this version imports. It is skipped.",
            "entries in the file are not preferences this version imports. They are skipped.",
        ));
    }
    if c.skipped.commands > 0 {
        lines.push(counted(
            c.skipped.commands,
            "shortcut is for a command this version does not have. It is skipped.",
            "shortcuts are for commands this version does not have. They are skipped.",
        ));
    }
    if c.skipped.keys > 0 {
        lines.push(counted(c.skipped.keys, "key cannot be used here. It is skipped.", "keys cannot be used here. They are skipped."));
    }
    for (key, keeps, loses) in &c.skipped.clashes {
        lines.push(format!(
            "Two commands want {}: “{}” gets it, as in the file, and “{}” is left without it.",
            key.label(),
            keeps.label(),
            loses.label()
        ));
    }
    lines
}

impl Transfer {
    /// Drop a file that waits to be confirmed: Preferences was closed or left.
    pub(super) fn close(&mut self) {
        self.review = None;
    }

    /// The two buttons, and what the last export or import did.
    pub(super) fn buttons(&mut self, ui: &mut egui::Ui, s: &Settings) {
        dialog::heading(ui, "Export and import");
        ui.horizontal_wrapped(|ui| {
            if dialog::secondary(ui, "Export settings…", true)
                .on_hover_text("Save your preferences, shortcuts and colours to a file, to use them on another PC")
                .clicked()
                && let Some(path) = (self.pick)(FileOp::Export, self.last.as_deref())
            {
                self.note = Some(match transfer::export_to(&path, s) {
                    Ok(()) => (true, format!("Exported to {}", path.display())),
                    Err(e) => (false, format!("Could not export: {e}")),
                });
                self.last = Some(path);
            }
            if dialog::secondary(ui, "Import settings…", true)
                .on_hover_text("Read an exported settings file. You see what it would change before anything does.")
                .clicked()
                && let Some(path) = (self.pick)(FileOp::Import, self.last.as_deref())
            {
                match transfer::File::read(&path).and_then(|file| Ok((file.review(s)?, file))) {
                    Ok((changes, file)) => {
                        self.note = None;
                        self.review = Some(Review { path: path.clone(), file, changes });
                    }
                    Err(e) => self.note = Some((false, format!("{e} Nothing was changed."))),
                }
                self.last = Some(path);
            }
        });
        ui.weak(
            "The file holds your preferences, shortcuts and colours. Folders, recent projects, reporting choices and your account stay on this PC.",
        );
        if let Some((ok, note)) = &self.note {
            let text = RichText::new(note).small();
            ui.label(if *ok { text.weak() } else { text.color(ui.visuals().error_fg_color) });
        }
    }

    /// The window that shows what the file would change and asks. True when
    /// the settings were changed.
    pub(super) fn review_window(&mut self, ctx: &egui::Context, s: &mut Settings) -> bool {
        let Some(review) = &self.review else { return false };
        let (mut open, mut import, mut cancel) = (true, false, false);
        dialog::window(ctx, "Import settings").open(&mut open).collapsible(false).resizable(false).default_width(460.).show(ctx, |ui| {
            let c = &review.changes;
            let name = review.path.file_name().unwrap_or(review.path.as_os_str()).to_string_lossy();
            ui.add(egui::Label::new(format!("From {name}")).wrap()).on_hover_text(review.path.display().to_string());
            ui.add_space(4.);
            if c.any() {
                for line in summary(c) {
                    ui.label(line);
                }
            } else {
                ui.label("These settings are already in use. Nothing would change.");
            }
            for line in left_out(c) {
                ui.add(egui::Label::new(RichText::new(line).weak()).wrap());
            }
            if c.any() {
                ui.add_space(4.);
                ui.weak("Your settings as they are now are kept in a backup file first.");
            }
            dialog::actions(ui, |ui| {
                cancel = dialog::secondary(ui, "Cancel", true).clicked();
                import = dialog::primary(ui, "Import", c.any()).clicked();
            });
        });
        if !import {
            if cancel || !open {
                self.review = None;
            }
            return false;
        }
        let Some(review) = self.review.take() else { return false };
        match review.file.apply(s, self.folder.as_deref()) {
            Ok(backup) => {
                super::apply(ctx, s);
                let kept = match backup {
                    Some(file) => format!("Your settings as they were are kept in {}.", file.display()),
                    None => "No backup was made: this PC has no settings folder.".into(),
                };
                let from = review.path.display();
                self.note = Some((
                    true,
                    format!("Imported from {from}. {kept} Windows that are already open may show some of it only after a restart."),
                ));
                true
            }
            Err(e) => {
                self.note = Some((false, format!("{e} Nothing was changed.")));
                false
            }
        }
    }
}

impl crate::EditorWindow {
    /// This window took its project list layout and map list switches from
    /// the settings when it opened: they follow an import now, or the next
    /// change made in the list would save the old ones over it.
    pub(crate) fn follow_imported_settings(&mut self) {
        let s = &self.settings;
        if let Some(b) = &mut self.browser {
            b.columns = crate::browser::tidy_columns(s.columns.clone());
            b.sort = s.sort.unwrap_or(b.sort);
            b.descending = s.descending;
            b.options = s.list_options;
            // Putting the filters back has the rows sorted again.
            let filters = std::mem::take(&mut b.filters);
            b.set_filters(filters);
        }
        self.maps.controls.show_ids = s.map_ids;
        self.maps.controls.view_by = s.map_view_by;
        self.maps.define_next = s.map_define_next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::{self, Action};
    use crate::prefs_ui::{Outcome, Page, Prefs};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn an_import_shows_what_changes_and_asks_and_an_export_writes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let (file, folder) = (dir.path().join("mine.json"), dir.path().join("config"));
        let mut mine = Settings { restore_last: true, theme: crate::theme::ThemeKind::Dark, ..Default::default() };
        mine.keys.insert("find".into(), vec!["Ctrl+H".into()]);
        transfer::export_to(&file, &mine).unwrap();

        let chosen = file.clone();
        let transfer = Transfer { pick: Box::new(move |_, _| Some(chosen.clone())), folder: Some(folder.clone()), ..Default::default() };
        let mut prefs = Prefs { transfer, ..Prefs::default() };
        prefs.open_at(Page::General);
        let mut h = Harness::builder().with_size([900.0, 800.0]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (prefs, settings, seen): &mut (Prefs, Settings, Outcome)| {
                let out = prefs.show(ui.ctx(), settings);
                seen.save |= out.save;
                seen.imported |= out.imported;
            },
            (prefs, Settings::default(), Outcome::default()),
        );
        h.run();
        h.run();

        // Cancel changes nothing and writes nothing.
        h.get_by_label("Import settings…").click();
        h.run();
        for line in ["1 preference changes", "1 shortcut changes", "The theme or the colours change"] {
            assert!(h.query_by_label(line).is_some(), "{line}");
        }
        h.get_by_label("Cancel").click();
        h.run();
        assert_eq!(h.state().1, Settings::default());
        assert!(!folder.exists() && h.state().2 == Outcome::default());

        // Import applies it at once, asks for it to be saved, and says where the backup is.
        h.get_by_label("Import settings…").click();
        h.run();
        h.get_by_label("Import").click();
        h.run();
        h.run();
        let now = h.state().1.clone();
        assert!(now.restore_last && now.theme == crate::theme::ThemeKind::Dark);
        assert_eq!(keymap::get(&h.ctx).key_action(egui::Key::H, None, egui::Modifiers::CTRL), Some(Action::Find));
        assert!(h.ctx.global_style().visuals.dark_mode);
        assert!(h.state().2.save && h.state().2.imported);
        let backup = std::fs::read_dir(&folder).unwrap().next().unwrap().unwrap().path();
        assert_eq!(Settings::from_bytes(&std::fs::read(&backup).unwrap()), Settings::default());
        assert!(h.query_by_label_contains(&backup.display().to_string()).is_some(), "the note names the backup");

        // Export writes what is in use now.
        std::fs::remove_file(&file).unwrap();
        h.get_by_label("Export settings…").click();
        h.run();
        assert_eq!(std::fs::read(&file).unwrap(), transfer::export(&now).unwrap());
    }
}
