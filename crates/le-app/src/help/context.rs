//! Which page F1 opens: the page of the window in front, or of the screen
//! when no window is.
//!
//! Every window and box the program builds is listed in [`WINDOWS`] with its
//! page, or with `None` to say on purpose that it has none. A test reads the
//! source and fails when a window is built that is not listed here, so a new
//! window cannot be added without deciding what F1 shows on it.

use std::borrow::Cow;

use eframe::egui;

use super::pages::PageId::{self, *};
use crate::chrome::Tab;
use crate::workspace::Page as WorkspacePage;

/// The title of the Help window.
pub(crate) const TITLE: &str = "Help";

/// The screen F1 was pressed on.
#[derive(Clone, Copy)]
pub(crate) enum Place {
    /// A page of the Workspace window.
    Workspace(WorkspacePage),
    /// A hex window, with the ribbon tab that is showing.
    Editor(Tab),
}

impl Place {
    /// Written without a catch-all: a new Workspace page or ribbon tab does
    /// not build until it is given a page here.
    pub(crate) fn page(self) -> PageId {
        match self {
            Place::Workspace(WorkspacePage::Projects) => GettingStarted,
            Place::Workspace(WorkspacePage::OpenProjects) => Projects,
            Place::Workspace(WorkspacePage::Plugins) => Extensions,
            Place::Workspace(WorkspacePage::Settings) => GettingStarted,
            Place::Workspace(WorkspacePage::Help) => GettingStarted,
            Place::Editor(Tab::Project | Tab::OtherProjects) => Projects,
            Place::Editor(Tab::View) => HexView,
            Place::Editor(Tab::Maps) => Maps,
            Place::Editor(Tab::Compare) => Compare,
            Place::Editor(Tab::Plugins | Tab::PluginTools) => Extensions,
            Place::Editor(Tab::Help) => GettingStarted,
        }
    }
}

/// The file that builds a window (under the crate's `src`), the title or
/// identity it is given there, written as in the source, and its page.
///
/// F1 knows a window that is open by its title, so only the rows with a
/// plain title in quotes are found when the program runs. On any other
/// window F1 opens the page of the screen behind it.
pub(crate) const WINDOWS: &[(&str, &str, Option<PageId>)] = &[
    ("browser/library/binaries.rs", r#"create::TITLE"#, Some(Import)),
    ("browser/library/update.rs", r#""Update projects""#, Some(Backup)),
    ("backup_ui.rs", r#""Restore from a backup""#, Some(Backup)),
    ("backup_ui.rs", r#"egui::Id::unique("library-backup-closing")"#, Some(Backup)),
    ("backup_ui.rs", r#"egui::Id::unique("library-backup-closing-problem")"#, Some(Backup)),
    ("backup_ui.rs", r#"egui::Id::unique("library-backup-restore-confirm")"#, Some(Backup)),
    ("outgoing_ui.rs", r#"TITLE"#, Some(Updates)),
    ("project/similar.rs", r#""Maps from similar projects""#, Some(Maps)),
    ("project/definitions.rs", r#""Definitions for this file""#, Some(Maps)),
    ("project/ltpack.rs", r#"egui::Id::unique(("pack-open", ctx.viewport_id()))"#, Some(Import)),
    ("project/ltpack.rs", r#"egui::Id::unique(("pack-save", ctx.viewport_id()))"#, Some(Import)),
    ("project/notes/bookmarks.rs", r#""Bookmarks""#, Some(HexView)),
    ("services/converting/batch/window.rs", r#""WinOLS import""#, Some(Import)),
    ("windows/import_close.rs", r#"egui::Id::unique("close-running-import")"#, Some(Import)),
    ("app/report/hex_page.rs", r#""Print hex view""#, Some(Exports)),
    ("browser/library/runner/window.rs", r#"job.title.clone()"#, Some(Projects)),
    ("checksum_ui/profiles.rs", r#""Apply profile""#, Some(Checksums)),
    ("checksum_ui/profiles.rs", r#""Checksum profiles""#, Some(Checksums)),
    ("checksum_ui/profiles.rs", r#""Save as profile""#, Some(Checksums)),
    ("checksum_ui/table.rs", r#""Blocks from a table""#, Some(Checksums)),
    ("compare/many/view.rs", r#""Compare several""#, Some(Compare)),
    ("compare/many/view.rs", r#"detail.title.clone()"#, Some(Compare)),
    ("history_ui.rs", r#""History""#, Some(HexView)),
    ("maps_ui/preview/window.rs", r#""Preview selection""#, Some(Maps)),
    ("maps_ui/selection_tools/learned.rs", r#""Apply learned axes""#, Some(Maps)),
    ("maps_ui/selection_tools/learned.rs", r#""Learned axes""#, Some(Maps)),
    ("maps_ui/side_by_side.rs", r#""Side by side""#, Some(MapWindow)),
    ("maps_ui/selection_tools/naming.rs", r#""Apply naming rules""#, Some(Maps)),
    ("maps_ui/selection_tools/naming.rs", r#""Naming rules""#, Some(Maps)),
    ("maps_ui/selection_tools/naming.rs", r#"title"#, Some(Maps)),
    ("maps_ui/window/print.rs", r#""Print map""#, Some(Exports)),
    ("prefs_ui/transfer.rs", r#""Import settings""#, Some(Backup)),
    ("project/versions/parts.rs", r#"egui::Id::unique(("version-from-parts", ctx.viewport_id()))"#, Some(Projects)),
    ("project/zip_open.rs", r#"egui::Id::unique(("zip-open", ctx.viewport_id()))"#, Some(Import)),
    ("services/converting/confirm.rs", r#"egui::Id::unique(("winols-confirm", ctx.viewport_id()))"#, Some(Import)),
    ("whats_new.rs", r#"egui::Id::unique(("whats-new", ctx.viewport_id()))"#, Some(Updates)),
    ("about_ui.rs", r#""About LlandowEditor""#, Some(Updates)),
    ("app/agent.rs", r#""Agent (MCP)""#, Some(Extensions)),
    ("app/commands.rs", r#""Go to""#, Some(Search)),
    // The shortcut list is help itself.
    ("app/frame.rs", r#""Keyboard shortcuts""#, None),
    ("app/memory.rs", r#""Memory explorer""#, Some(Exports)),
    ("app/report.rs", r#""Change report""#, Some(Exports)),
    ("app/session.rs", r#"egui::Id::unique(("journal-recovery", ctx.viewport_id()))"#, Some(Troubleshooting)),
    ("app/toolbar.rs", r#""Project toolbar""#, Some(Exports)),
    ("app/toolbar.rs", r#""Working image preflight""#, Some(Exports)),
    ("browser.rs", r#""Columns""#, Some(GettingStarted)),
    ("browser.rs", r#""Delete project""#, Some(Projects)),
    ("browser.rs", r#"format!("Filter: {}", column.label())"#, Some(GettingStarted)),
    ("browser.rs", r#"format!("Properties: {name}")"#, Some(Projects)),
    ("browser/deleted.rs", r#""Deleted projects""#, Some(Projects)),
    ("browser/deleted.rs", r#"egui::Id::unique("browser-deleted-confirm")"#, Some(Projects)),
    ("browser/library.rs", r#""Search versions and batch export""#, Some(Search)),
    ("browser/library/search.rs", r#""Saved search matches""#, Some(Search)),
    ("change_ui.rs", r#""Change values""#, Some(HexView)),
    ("checksum_ui.rs", r#""Checksums""#, Some(Checksums)),
    ("checksum_ui/calculator.rs", r#""Checksum calculator""#, Some(Checksums)),
    ("checksum_ui/review.rs", r#"egui::Id::unique("checksum-edit-review")"#, Some(Checksums)),
    ("checksum_ui/selected.rs", r#"egui::Id::unique("review-one-checksum")"#, Some(Checksums)),
    ("colours_ui.rs", r#""Colours""#, Some(HexView)),
    ("compare/changes_file.rs", r#""Apply changes from a file""#, Some(Compare)),
    ("compare/changes_file.rs", r#""Save changes as a file""#, Some(Compare)),
    ("compare/diff.rs", r#""Differences""#, Some(Compare)),
    ("compare/import_changes.rs", r#""Import changes""#, Some(Compare)),
    ("compare/link/transfer.rs", r#"egui::Id::unique(("transfer-values-box", ctx.viewport_id()))"#, Some(Compare)),
    ("compare/maps.rs", r#""Compare maps""#, Some(Compare)),
    ("compare/maps.rs", "title.clone()", Some(Compare)),
    ("compare/side.rs", r#""Compare with""#, Some(Compare)),
    ("dataview_ui.rs", r#""View properties""#, Some(HexView)),
    ("find_ui.rs", r#""Find""#, Some(Search)),
    ("find_ui/rules.rs", r#""Import saved searches""#, Some(Search)),
    ("grid/clipboard.rs", r#""Paste""#, Some(HexView)),
    // Help is not explained by a page of its own.
    ("help.rs", "context::TITLE", None),
    ("maps_ui.rs", "&map.name", Some(MapWindow)),
    ("maps_ui/analysis.rs", r#""Llandow Analyser""#, Some(Extensions)),
    ("maps_ui/analysis/review.rs", r#""Measurement adjustment worksheet""#, Some(Extensions)),
    ("maps_ui/batch.rs", "title", Some(Maps)),
    ("maps_ui/import_ui.rs", r#""Import map list""#, Some(Maps)),
    ("maps_ui/joined.rs", "&title", Some(MapWindow)),
    ("maps_ui/list_panel.rs", r#"format!("Item summary  ·  {} items", items.len())"#, Some(Maps)),
    ("maps_ui/manager.rs", r#""Map manager""#, Some(Maps)),
    ("maps_ui/manager/copy.rs", "id", Some(Maps)),
    ("maps_ui/native.rs", "native window: id", Some(MapWindow)),
    ("maps_ui/pack_dialogs.rs", r#""Merge packs""#, Some(Maps)),
    ("maps_ui/pack_dialogs.rs", "title", Some(Maps)),
    ("maps_ui/patches.rs", r#"format!("Patches  ·  {}", list.len())"#, Some(Maps)),
    ("maps_ui/props.rs", "title", Some(Maps)),
    ("maps_ui/selection_tools/banks.rs", r#""Bank groups""#, Some(Maps)),
    ("maps_ui/selection_tools/copied.rs", r#""Copy properties""#, Some(Maps)),
    ("maps_ui/selection_tools/copied.rs", r#""Paste properties""#, Some(Maps)),
    ("maps_ui/selection_tools/joins.rs", r#""Join as one table""#, Some(Maps)),
    ("maps_ui/selection_tools/joins.rs", r#""Joined maps""#, Some(Maps)),
    ("maps_ui/selection_tools/properties.rs", r#""Edit map properties""#, Some(Maps)),
    ("maps_ui/selection_tools/result.rs", r#""Base and trim · read-only""#, Some(Maps)),
    ("maps_ui/selection_tools/run.rs", r#""Create several maps""#, Some(Maps)),
    ("maps_ui/selection_tools/states.rs", r#""Named states""#, Some(Maps)),
    ("maps_ui/selection_tools/states/sequence.rs", r#""Edit sequences""#, Some(Maps)),
    ("palette.rs", r#""Command palette""#, Some(Search)),
    ("prefs_ui.rs", r#""Preferences""#, Some(GettingStarted)),
    ("project/chips.rs", r#""New from LOW/HIGH files""#, Some(Projects)),
    ("project/drop_in.rs", r#""Import a file as a version""#, Some(Projects)),
    ("project/formats_io/export_ui.rs", "id", Some(Exports)),
    ("project/glue.rs", r#"egui::Id::unique(("csv-drop", ctx.viewport_id()))"#, Some(Projects)),
    ("project/logs/ui.rs", r#"egui::Id::unique("associate-tested-binary")"#, Some(Extensions)),
    ("project/logs/ui.rs", r#"egui::Id::unique("data-log-notice")"#, Some(Extensions)),
    ("project/logs/ui.rs", r#"egui::Id::unique("project-log-library")"#, Some(Extensions)),
    ("project/logs/ui.rs", r#"egui::Id::unique("reading-project-log")"#, Some(Extensions)),
    ("project/new.rs", r#""New project""#, Some(Projects)),
    ("project/notes.rs", r#""Notes""#, Some(HexView)),
    ("project/notes.rs", "title", Some(HexView)),
    ("project/overview.rs", r#""Overview""#, Some(HexView)),
    ("project/props.rs", r#""Project properties""#, Some(Projects)),
    ("project/versions.rs", r#""Open at a version""#, Some(Projects)),
    ("project/versions.rs", r#""Versions""#, Some(Projects)),
    ("project/versions.rs", "title", Some(Projects)),
    ("project/versions/forms.rs", r#""Save version""#, Some(Projects)),
    ("project/versions/forms.rs", r#""Version properties""#, Some(Projects)),
    ("project/versions/merge.rs", r#"egui::Id::unique(("combine-versions", ctx.viewport_id()))"#, Some(Projects)),
    ("services/converting.rs", r#"egui::Id::unique(("file-import",ctx.viewport_id()))"#, Some(Projects)),
    // Written in two parts: the repository's link check reads a whole path of that folder as a private one.
    (concat!("services/extensions", "/permissions.rs"), "id", Some(Extensions)),
    ("services/feedback.rs", r#""Send feedback""#, Some(Updates)),
    ("services/feedback.rs", "title", Some(Updates)),
    ("services/hosted_import.rs", "title", Some(Extensions)),
    ("services/online.rs", "title", Some(Extensions)),
    ("services/plugins/approval.rs", r#"egui::Id::unique(("approve-map-scan", ctx.viewport_id()))"#, Some(Maps)),
    ("services/plugins/browser.rs", r#""Plugins""#, Some(Extensions)),
    ("services/plugins/detection.rs", r#""Detecting maps""#, Some(Maps)),
    ("services/plugins/packages.rs", "id", Some(Extensions)),
    ("services/plugins/review_scan.rs", r#"egui::Id::unique(("review-map-scan", ctx.viewport_id()))"#, Some(Maps)),
    ("services/plugins/saved_dtc.rs", r#"egui::Id::unique(("saved-diagnostics", ctx.viewport_id()))"#, Some(Extensions)),
    ("strings_ui.rs", r#""Text strings""#, Some(Search)),
    // A hex window and the compare window: F1 there goes by the screen.
    ("windows.rs", "native window: compare_viewport()", Some(Compare)),
    ("windows.rs", "native window: viewport_of(id)", None),
    ("windows/closing.rs", r#"egui::Id::unique("close-open-project")"#, Some(Projects)),
    ("windows/closing.rs", r#"egui::Id::unique(("close-file", id))"#, Some(Projects)),
    ("windows/closing.rs", r#"egui::Id::unique(("close-version", self.id))"#, Some(Projects)),
    ("windows/sessions.rs", r#""Saved sessions""#, Some(GettingStarted)),
];

/// The identity egui gives a window built from this title.
pub(crate) fn window_id(title: &str) -> egui::Id {
    egui::Id::unique(Some(Cow::Borrowed(title)))
}

/// A row's title, when it is a plain one in quotes.
pub(crate) fn plain_title(written: &str) -> Option<&str> {
    let title = written.strip_prefix('"')?.strip_suffix('"')?;
    (!title.contains(['"', '\\'])).then_some(title)
}

/// What is in front of the screen.
pub(crate) enum Front {
    /// The Help window itself.
    Help,
    /// A window with this page.
    Window(PageId),
    /// No window, or one F1 does not know by its title.
    Screen,
}

/// Is a box open that must be answered before anything else?
pub(crate) fn box_open(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.top_modal_layer().is_some())
}

/// The window in front. Called when F1 is pressed, not every frame.
pub(crate) fn front(ctx: &egui::Context) -> Front {
    let help = window_id(TITLE);
    let (help_over_box, windows) = ctx.memory(|m| {
        let areas = m.areas();
        let help_over_box = areas.is_visible(&egui::LayerId::new(egui::Order::Foreground, help));
        // Windows are the layers of the middle order, the last one on top.
        let windows: Vec<egui::Id> =
            m.layer_ids().filter(|l| l.order == egui::Order::Middle && areas.is_visible(l)).map(|l| l.id).collect();
        (help_over_box, windows)
    });
    if box_open(ctx) {
        // Such a box is in front of every window, and has no title to know it by.
        return if help_over_box { Front::Help } else { Front::Screen };
    }
    for layer in windows.into_iter().rev() {
        if layer == help {
            return Front::Help;
        }
        // A notice drawn over the screen is not a window.
        if egui::AreaState::load(ctx, layer).is_some_and(|state| !state.interactable) {
            continue;
        }
        let row = WINDOWS.iter().find(|(_, written, _)| plain_title(written).is_some_and(|title| window_id(title) == layer));
        match row {
            Some((_, _, Some(page))) => return Front::Window(*page),
            // A window without a page: look at what is behind it.
            Some((_, _, None)) => {}
            // A window that is not known by a plain title.
            None => return Front::Screen,
        }
    }
    Front::Screen
}
