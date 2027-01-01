//! One editor per viewport. The shell survives a change of document. Image
//! tools own their jobs and dialogs, and are replaced together at a switch.

use crate::*;

/// One visible surface. The project list may cover an existing document,
/// including a standalone binary that has no Project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    Start,
    Projects,
    Editor,
    ProjectsOverEditor,
}

impl Screen {
    pub(crate) fn browsing(self) -> bool {
        matches!(self, Self::Projects | Self::ProjectsOverEditor)
    }

    pub(crate) fn browse(self) -> Self {
        match self {
            Self::Start | Self::Projects => Self::Projects,
            Self::Editor | Self::ProjectsOverEditor => Self::ProjectsOverEditor,
        }
    }

    /// Opening another window leaves a standalone project list visible.
    pub(crate) fn dismiss_browser(self) -> Self {
        if self == Self::ProjectsOverEditor { Self::Editor } else { self }
    }
}

pub(crate) struct EditorWindow {
    pub(crate) workspace: crate::workspace::Workspace,
    pub(crate) grid: HexGrid,
    pub(crate) plot: Plot2D,
    pub(crate) show_plot: bool,
    /// The split view's other pane, while the file is shown twice.
    pub(crate) split: Option<crate::split::SplitView>,
    pub(crate) source: String,
    pub(crate) application: std::rc::Rc<crate::app::application::Application>,
    /// Set once when the extension stopped after an internal error; shown in the status bar.
    pub(crate) extension_note: Option<String>,
    pub(crate) project: Option<Project>,
    /// Why the project could not be opened, or why the last edit was not kept.
    pub(crate) project_problem: Option<String>,
    pub(crate) screen: Screen,
    /// Created the first time the browser is shown.
    pub(crate) browser: Option<browser::Browser>,
    pub(crate) logs: crate::project::logs::Panel,
    pub(crate) settings: crate::app::settings::Settings,
    /// The Plugins window and the plugin host behind it.
    pub(crate) plugins: crate::services::plugins::PluginsWindow,
    pub(crate) versions: crate::project::versions::VersionsUi,
    /// Tied to the first imported image, independent of the working version.
    pub(crate) identity: crate::project::identity::ProjectIdentity,
    /// The "Compare with…" window and the compare sides it chose.
    pub(crate) compare: crate::compare::side::ComparePicker,
    /// The "Compare several" window.
    pub(crate) compare_many: crate::compare::many::CompareMany,
    /// Notes and markers: the editor and the list.
    pub(crate) notes: crate::project::notes::NotesUi,
    pub(crate) maps: maps_ui::MapsUi,
    /// For background work to wake the window.
    pub(crate) ctx: egui::Context,
    /// What this window asks of the app's other windows (`windows`).
    pub(crate) asks: Vec<windows::Ask>,
    /// The bar of a comparison with a project open in another window.
    pub(crate) link: Option<crate::compare::link::View>,
    pub(crate) shell: Shell,
    pub(crate) tools: DocumentTools,
    /// A ZIP being looked at; it outlives the document a choice opens.
    pub(crate) zip: crate::project::zip_open::ZipOpen,
    /// A project being saved as one file, and one such file being opened.
    pub(crate) pack: crate::project::ltpack::PackUi,
    pub(crate) session: Session,
    pub(crate) timing: Timing,
}

pub(crate) struct Shell {
    /// Help > What's new.
    pub(crate) whats_new: crate::whats_new::WhatsNew,
    /// Help > What leaves this computer.
    pub(crate) outgoing: crate::outgoing_ui::Outgoing,
    /// Help > About and Help > Licence.
    pub(crate) about: about_ui::AboutUi,
    /// Crash reports and Help > Feedback.
    pub(crate) feedback: crate::services::feedback::FeedbackUi,
    /// The Preferences window, with the Colours and Keys pages.
    pub(crate) prefs: prefs_ui::Prefs,
    /// The command palette (`Ctrl+Shift+P`).
    pub(crate) palette: palette::Palette,
    /// The Help window (`F1`).
    pub(crate) help: crate::help::HelpUi,
    pub(crate) shortcuts_open: bool,
    pub(crate) shortcut_filter: String,
    /// Title bar, ribbon and File backstage.
    pub(crate) chrome: chrome::Chrome,
}

pub(crate) struct Session {
    /// Waiting for the launch check (if there is one) before it is opened.
    pub(crate) pending_project: Option<ProjectTarget>,
    /// Where to put the cursor when the project being reopened has loaded.
    pub(crate) restore_cursor: Option<usize>,
    /// When the cursor was last kept in the settings for next time.
    pub(crate) saved: Instant,
    /// The last persisted project view. Failed attempts leave this unchanged.
    pub(crate) view_saved: Option<le_core::project::ViewSettings>,
    pub(crate) view_retry_at: Option<Instant>,
    /// Secondary windows contribute recent projects but never change the launch target.
    pub(crate) secondary: bool,
    /// Managed editors are independent native windows underneath Workspace.
    pub(crate) managed: bool,
    pub(crate) document: Option<crate::workspace::OpenEditor>,
    pub(crate) sync_position: bool,
    /// This viewport's signed byte displacement from the global sync position.
    pub(crate) sync_offset: i64,
    pub(crate) can_sync: bool,
    pub(crate) map_history: std::rc::Rc<std::cell::RefCell<le_core::edit::History>>,
    pub(crate) seen_packs: u64,
    pub(crate) checked_draft: Option<(crate::app::document::ImageSession, u64)>,
    pub(crate) seen_original: String,
    pub(crate) seen_versions: Option<String>,
    pub(crate) seen_manifest: Option<String>,
    /// A user can accept the account after opening projects in several windows.
    pub(crate) saw_account: bool,
    /// Set when replacing a document or working copy invalidates the comparison.
    pub(crate) unlink: bool,
    pub(crate) recovery: Option<crate::app::session::Recovery>,
    pub(crate) paste: Option<crate::app::commands::PasteRequest>,
}

pub(crate) struct DocumentTools {
    /// Lives only for this open project and working version.
    pub(crate) agent: super::agent::Agent,
    pub(super) toolbar: super::toolbar::Toolbar,
    pub(crate) saved_matches: Option<Box<browser::SavedMatches>>,
    pub(crate) goto_open: bool,
    pub(crate) goto_text: String,
    pub(crate) goto_error: Option<String>,
    /// The view properties window (`Alt+Enter`) is open.
    pub(crate) view_props: bool,
    pub(crate) change: change_ui::ChangeDialog,
    pub(crate) diff_list: crate::compare::diff::DiffList,
    /// The Checksums window and the project's checksum blocks.
    pub(crate) report: super::report::Report,
    pub(crate) hex_print: super::report::hex_page::HexPrint,
    pub(crate) memories: super::memory::Inspector,
    pub(crate) checksums: checksum_ui::ChecksumWindow,
    /// The online tools an account extension offers: DTC tables, containers.
    pub(crate) online: crate::services::online::OnlineTools,
    pub(crate) find: find_ui::FindDialog,
    /// The list of readable text in the memory on screen.
    pub(crate) strings: strings_ui::TextStrings,
    pub(crate) props: crate::project::props::PropertiesForm,
    pub(crate) export_ask: Option<crate::project::formats_io::ExportAsk>,
    /// Importing an ECU file as a version (dropped or chosen).
    pub(crate) import_wizard: Option<crate::project::drop_in::ImportWizard>,
    /// A file being turned into a binary by a file converter (a plugin or extension).
    pub(crate) incoming: Option<crate::services::converting::Incoming>,
    pub(crate) ols_import: Option<crate::services::converting::OlsImport>,
    /// The screen that asks before WinOLS projects are sent.
    pub(crate) ols_confirm: Option<crate::services::converting::Confirm>,
    /// The new-project dialog, while it is open.
    pub(crate) new_project: Option<crate::project::new::NewProjectDialog>,
    pub(crate) chips: Option<crate::project::chips::Import>,
    /// The Overview window; whether it is open is kept in the settings.
    pub(crate) overview: crate::project::overview::OverviewWindow,
    /// The History window; whether it is open is kept in the settings.
    pub(crate) history: crate::history_ui::HistoryPanel,
    /// File work waits until plugin providers have been discovered.
    pub(crate) deferred: Option<DeferredFile>,
    /// Generic CSV could be either a local log or a map conversion.
    pub(crate) csv_drop: Option<std::path::PathBuf>,
    /// Maps from similar projects of the library: the look, its banner and its window.
    pub(crate) similar: crate::project::similar::SimilarMaps,
    /// Definitions of the definitions folder made for this file: the look, its banner line and its window.
    pub(crate) definitions: crate::project::definitions::DefinitionOffers,
}

pub(crate) enum DeferredFile {
    Inputs(Vec<std::path::PathBuf>, crate::services::converting::Purpose),
    Ols(Vec<std::path::PathBuf>, crate::services::converting::Purpose),
    Drop(std::path::PathBuf),
    New(std::path::PathBuf),
    Import(std::path::PathBuf),
}

impl DocumentTools {
    pub(crate) fn new(settings: &crate::app::settings::Settings) -> Self {
        Self {
            agent: Default::default(),
            overview: crate::project::overview::OverviewWindow::new(settings.overview_open, settings.overview_bytes_per_px),
            history: crate::history_ui::HistoryPanel::new(settings.history_open),
            toolbar: Default::default(),
            saved_matches: None,
            goto_open: false,
            goto_text: String::new(),
            goto_error: None,
            view_props: false,
            change: Default::default(),
            diff_list: Default::default(),
            report: Default::default(),
            hex_print: Default::default(),
            memories: Default::default(),
            checksums: Default::default(),
            online: Default::default(),
            find: Default::default(),
            strings: strings_ui::TextStrings::new(settings.text_min_length),
            props: Default::default(),
            export_ask: None,
            import_wizard: None,
            incoming: None,
            ols_import: None,
            ols_confirm: None,
            new_project: None,
            chips: None,
            deferred: None,
            csv_drop: None,
            similar: Default::default(),
            definitions: Default::default(),
        }
    }
}

impl EditorWindow {
    /// Shared by startup, extra project windows and headless UI tests. Starts
    /// with a reference to the desktop services and fresh document state.
    pub(crate) fn new(
        ctx: &egui::Context,
        grid: HexGrid,
        settings: crate::app::settings::Settings,
        timing: Timing,
        application: std::rc::Rc<crate::app::application::Application>,
        plugins: crate::services::plugins::PluginsWindow,
    ) -> Self {
        let mut maps = maps_ui::MapsUi::with_ids(settings.map_ids, settings.map_filter.clone(), settings.map_view_by);
        maps.window_pos = settings.map_window_pos;
        maps.define_next = settings.map_define_next;
        Self {
            workspace: Default::default(),
            grid,
            plot: Default::default(),
            show_plot: true,
            split: None,
            source: String::new(),
            application,
            extension_note: None,
            project: None,
            project_problem: None,
            screen: Screen::Start,
            browser: None,
            logs: Default::default(),
            plugins,
            versions: Default::default(),
            identity: Default::default(),
            compare: Default::default(),
            compare_many: Default::default(),
            notes: Default::default(),
            maps,
            ctx: ctx.clone(),
            asks: Vec::new(),
            link: None,
            shell: Shell {
                help: Default::default(),
                shortcuts_open: false,
                shortcut_filter: String::new(),
                about: Default::default(),
                whats_new: Default::default(),
                outgoing: Default::default(),
                feedback: crate::services::feedback::FeedbackUi::disabled(),
                prefs: Default::default(),
                palette: Default::default(),
                chrome: Default::default(),
            },
            session: Session {
                view_saved: None,
                view_retry_at: None,
                pending_project: None,
                restore_cursor: None,
                saved: Instant::now(),
                secondary: false,
                managed: false,
                document: None,
                sync_position: false,
                sync_offset: 0,
                can_sync: false,
                map_history: Default::default(),
                seen_packs: 0,
                checked_draft: None,
                seen_original: String::new(),
                seen_versions: None,
                seen_manifest: None,
                saw_account: false,
                unlink: false,
                recovery: None,
                paste: None,
            },
            tools: DocumentTools::new(&settings),
            zip: Default::default(),
            pack: Default::default(),
            timing,
            settings,
        }
    }
}
