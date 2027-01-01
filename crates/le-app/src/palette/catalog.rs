//! Ribbon and toolbar commands and their availability in the current window.

use super::{Action, Cmd, Entry};
use crate::EditorWindow;
use crate::chrome::Availability;
use crate::grid::{DiffStep, RightPane, ZOOM_MAX, ZOOM_MIN};
use le_core::selection::Mode as SelMode;
use le_core::view::{Base, Show};

fn e(label: &str, cmd: Cmd, action: Option<Action>) -> Entry {
    Entry { label: label.to_string(), cmd, action }
}

/// The fixed commands. Versions and recent projects are added per window.
pub(super) fn commands() -> Vec<Entry> {
    use Action as A;
    let mut v = vec![
        e("File: Projects", Cmd::Projects, None),
        e("File: New project from a file", Cmd::NewProject, None),
        e("File: New project from LOW/HIGH chip files", Cmd::NewChips, None),
        e("File: Import project", Cmd::ImportProject, None),
        e("File: Project properties", Cmd::ProjectProperties, None),
        e("File: Identify the ECU with a plugin or extension", Cmd::IdentifyLocally, None),
        e("File: Preferences", Cmd::Preferences, Some(A::Preferences)),
        e("File: Back up the projects folder", Cmd::Backup, None),
        e("File: Close project", Cmd::CloseProject, None),
        e("File: Exit", Cmd::Exit, None),
        e("File: New window for another project", Cmd::NewWindow, None),
        e("Project: Open the project's folder", Cmd::OpenFolder, None),
        e("Project: Save version", Cmd::SaveVersion, Some(A::SaveVersion)),
        e("Project: Versions", Cmd::Versions, None),
        e("Project: Compare with…", Cmd::CompareWith, None),
        e("Compare: Compare several…", Cmd::CompareSeveral, None),
        e("Compare: Compare maps", Cmd::CompareMaps, None),
        e("Compare: Compare window", Cmd::CompareWindow, None),
        e("Compare: Stop comparing", Cmd::StopComparing, None),
        e("Current project: Import file as a version", Cmd::ImportFile, None),
        e("Project: Export file", Cmd::ExportFile, None),
        e("Project: Save as one file (.ltpack)", Cmd::SaveAsOneFile, None),
        e("Project: Checksums", Cmd::Checksums, None),
        e("Project: Saved DTC table", Cmd::SavedDtcTable, None),
        e("Review: Change report (PDF)", Cmd::ChangeReport, None),
        e("Review: Print hex view", Cmd::PrintHex, None),
        e("Review: Memory explorer and mirror ranges", Cmd::MemoryExplorer, None),
        e("Review: Project toolbar", Cmd::ProjectToolbar, None),
        e("Review: Preflight the working image", Cmd::Preflight, None),
        e("Review: Mirror ranges", Cmd::MirrorReview, None),
        e("Workspace: Saved sessions", Cmd::Sessions, None),
        e("Project: Online DTC tables", Cmd::DtcTables, None),
        e("Project: Open container online", Cmd::OpenContainer, None),
        e("Hex view: Undo", Cmd::Undo, Some(A::Undo)),
        e("Hex view: Redo", Cmd::Redo, Some(A::Redo)),
        e("Hex view: Copy cells", Cmd::Copy, None),
        e("Hex view: Paste cells", Cmd::Paste, None),
        e("Hex view: Edit bytes", Cmd::EditBytes, None),
        e("Hex view: Change the selection or cursor cell", Cmd::Change, Some(A::ChangeSet)),
        e("Hex view: Go to an address", Cmd::GoTo, Some(A::GoTo)),
        e("Hex view: Find and replace", Cmd::Find, Some(A::Find)),
        e("Hex view: Find the selection", Cmd::FindSelection, Some(A::FindSelection)),
        e("Hex view: Text strings", Cmd::TextStrings, None),
        e("Hex view: Logical addresses or file offsets", Cmd::LogicalAddresses, None),
        e("Hex view: Previous map", Cmd::Map(false), None),
        e("Hex view: Next map", Cmd::Map(true), None),
        e("Hex view: Follow pointer", Cmd::FollowPointer, None),
        e("Hex view: Notes and markers", Cmd::Notes, None),
        e("Hex view: Add or edit note", Cmd::AddNote, None),
        e("Hex view: Set or clear a bookmark", Cmd::Bookmark, None),
        e("Hex view: Bookmarks list", Cmd::Bookmarks, None),
        e("Hex view: Previous bookmark", Cmd::BookmarkStep(false), None),
        e("Hex view: Next bookmark", Cmd::BookmarkStep(true), None),
        e("Hex view: Differences list", Cmd::DiffList, Some(A::Differences)),
        e("Hex view: Only rows with differences", Cmd::DiffRows, None),
        e("Hex view: Show all rows", Cmd::AllRows, None),
        e("Hex view: First difference", Cmd::Diff(DiffStep::First), Some(A::DiffFirst)),
        e("Hex view: Previous difference", Cmd::Diff(DiffStep::Prev), Some(A::DiffPrevious)),
        e("Hex view: Next difference", Cmd::Diff(DiffStep::Next), Some(A::DiffNext)),
        e("Hex view: Last difference", Cmd::Diff(DiffStep::Last), Some(A::DiffLast)),
        e("Hex view: Difference steps against the Original only", Cmd::StepsOriginalOnly(true), None),
        e("Hex view: Difference steps against the reference", Cmd::StepsOriginalOnly(false), None),
        e("Hex view: Pause reference", Cmd::PauseReference(true), Some(A::PauseReference)),
        e("Hex view: Show the reference again", Cmd::PauseReference(false), Some(A::PauseReference)),
        e("Hex view: Zoom in", Cmd::ZoomIn, None),
        e("Hex view: Zoom out", Cmd::ZoomOut, None),
        e("Hex view: Zoom 100%", Cmd::ZoomReset, None),
        e("2D view: Zoom in", Cmd::PlotZoomIn, None),
        e("2D view: Zoom out", Cmd::PlotZoomOut, None),
        e("2D view: Whole file", Cmd::PlotWhole, None),
        e("Hex view: 8-bit cells", Cmd::Width(1, false), None),
        e("Hex view: 16-bit cells", Cmd::Width(2, false), None),
        e("Hex view: 32-bit cells", Cmd::Width(4, false), None),
        e("Hex view: Float cells", Cmd::Width(4, true), None),
        e("Hex view: HiLo byte order", Cmd::HiLo(true), None),
        e("Hex view: LoHi byte order", Cmd::HiLo(false), None),
        e("Hex view: Signed values", Cmd::Signed, None),
        e("Hex view: Hex numbers", Cmd::Base(Base::Hex), None),
        e("Hex view: Decimal numbers", Cmd::Base(Base::Decimal), None),
        e("Hex view: Binary numbers", Cmd::Base(Base::Binary), None),
        e("Hex view: Factor, offset and unit", Cmd::ViewProperties, Some(A::ViewProperties)),
        e("Hex view: Show current values", Cmd::Show(Show::Current), None),
        e("Hex view: Show original values", Cmd::Show(Show::Original), None),
        e("Hex view: Show the difference", Cmd::Show(Show::Difference), None),
        e("Hex view: Show the difference in %", Cmd::Show(Show::Percent), None),
        e("Hex view: 16 columns", Cmd::Columns(16), Some(A::DefaultLayout)),
        e("Hex view: Rows start at a multiple of the row", Cmd::ResetOrigin, None),
        e("Hex view: Text right of the cells", Cmd::RightPane(RightPane::Ascii), None),
        e("Hex view: Bars right of the cells", Cmd::RightPane(RightPane::Bars), None),
        e("Hex view: Nothing right of the cells", Cmd::RightPane(RightPane::None), None),
        e("Hex view: Bars fit the values on screen", Cmd::BarsFit, None),
        e("Hex view: Fade program code", Cmd::FadeCode, None),
        e("Hex view: Value shading", Cmd::ShadeValues, None),
        e("Hex view: Show checksum coverage", Cmd::ChecksumCoverage, None),
        e("Panes: 2D view", Cmd::Plot, Some(A::Plot)),
        e("Panes: 2D view fits the values", Cmd::PlotFit, None),
        e("Panes: Split view", Cmd::SplitView, None),
        e("Panes: Other pane", Cmd::OtherPane, Some(A::OtherPane)),
        e("Hex view: Map list", Cmd::MapList, None),
        e("Panes: Item summary", Cmd::ItemSummary, None),
        e("Maps: Patches", Cmd::Patches, None),
        e("Maps: Map manager (packs, languages, definitions)", Cmd::MapManager, None),
        e("Maps: Link to Llandow Analyser", Cmd::Analyser, None),
        e("Maps: Data logs · Open log in Llandow Analyser", Cmd::OpenLog, None),
        e("Panes: Overview", Cmd::Overview, None),
        e("Panes: Data inspector", Cmd::DataInspector, None),
        e("Panes: History of undo steps", Cmd::History, None),
        e("Selection: Select changes", Cmd::SelectChanges, Some(A::SelectChanges)),
        e("Selection: Clear the selection", Cmd::ClearSelection, Some(A::ClearSelection)),
        e("Selection: Save the selection", Cmd::SaveSelection, Some(A::SaveSelection)),
        e("Selection: Load a selection", Cmd::LoadSelection, Some(A::LoadSelection)),
        e("Maps: Define map", Cmd::DefineMap, Some(A::DefineMap)),
        e("Maps: Preview selection", Cmd::PreviewSelection, None),
        e("Maps: Import map list", Cmd::ImportMapList, None),
        e("Maps: Maps from similar projects", Cmd::SimilarProjectMaps, None),
        e("Maps: Definitions for this file", Cmd::FileDefinitions, None),
        e("Plugins: Manage plugins", Cmd::Plugins, None),
        e("Plugins: Agent (MCP) · Connect a local AI client and review edits", Cmd::Agent, None),
        e("Plugins: Install package", Cmd::InstallPlugin, None),
        e("Plugins: Rescan plugins folder", Cmd::RescanPlugins, None),
        e("Maps: Find maps", Cmd::DetectMaps, None),
        e("Maps: Structural scan", Cmd::ScanSettings, None),
        e("Help: Help pages", Cmd::Help, Some(A::Help)),
        e("Help: Keyboard shortcuts", Cmd::Shortcuts, Some(A::Shortcuts)),
        e("Help: Colours", Cmd::Colours, None),
        e("Help: What's new", Cmd::WhatsNew, None),
        e("Help: What leaves this computer", Cmd::Outgoing, None),
        e("Help: About LlandowEditor", Cmd::About(crate::about_ui::Page::About), None),
        e("Help: Licence", Cmd::About(crate::about_ui::Page::Licence), None),
        e("Help: Send feedback", Cmd::Feedback(le_services::feedback::Kind::Other), None),
        e("Help: Report a bug", Cmd::Feedback(le_services::feedback::Kind::Bug), None),
        e("Help: Report a problem", Cmd::Feedback(le_services::feedback::Kind::Problem), None),
        e("Help: Request a feature", Cmd::Feedback(le_services::feedback::Kind::Feature), None),
        #[cfg(feature = "dev-tools")]
        e("Developer: Crash now (tests the crash report)", Cmd::TestCrash, None),
    ];
    for mode in [SelMode::Consecutive, SelMode::Rectangle, SelMode::Rows, SelMode::Columns] {
        v.push(Entry { label: format!("Selection: {} mode", mode.label()), cmd: Cmd::SelectionMode(mode), action: None });
    }
    v.extend(crate::maps_ui::TableCommand::PALETTE.iter().map(|&(label, command)| e(label, Cmd::MapTable(command), None)));
    v
}

fn show_key(show: Show) -> Option<Action> {
    match show {
        Show::Current => None,
        Show::Original => Some(Action::ShowOriginal),
        Show::Difference => Some(Action::ShowDifference),
        Show::Percent => Some(Action::ShowPercent),
    }
}

/// Available entries only. The palette itself is already open.
pub(crate) fn entries(app: &EditorWindow) -> Vec<Entry> {
    let grid = &app.grid;
    let project = app.project.as_ref();
    let availability = Availability::of(app);
    let mut entries = commands();
    entries.retain(|entry| {
        availability.allows(&entry.cmd)
            && match &entry.cmd {
                Cmd::ZoomIn => grid.zoom < ZOOM_MAX,
                Cmd::ZoomOut => grid.zoom > ZOOM_MIN,
                Cmd::ZoomReset => grid.zoom != 1.0,
                Cmd::PlotZoomIn | Cmd::PlotFit => app.show_plot,
                Cmd::OtherPane => app.split.is_some(),
                Cmd::PlotZoomOut | Cmd::PlotWhole => app.show_plot && !app.plot.shows_all(grid),
                Cmd::HiLo(hilo) => grid.view.mode.width() > 1 && grid.view.hilo() != *hilo,
                Cmd::DiffRows => !grid.difference_rows_only(),
                Cmd::AllRows => grid.row_filter_active(),
                Cmd::StepsOriginalOnly(on) => app.settings.diff_steps_original_only != *on,
                Cmd::PauseReference(paused) => grid.image.reference_paused() != *paused,
                Cmd::Signed => !grid.view.mode.is_float(),
                Cmd::ResetOrigin => !grid.origin.is_multiple_of(grid.bytes_per_row()),
                Cmd::BarsFit => grid.right == RightPane::Bars,
                Cmd::MapTable(_) => app.maps.has_active_table(),
                _ => true,
            }
    });
    if !app.session.managed {
        // Sessions belong to the Workspace.
        entries.retain(|e| e.cmd != Cmd::Sessions);
    }
    if app.session.managed {
        // Keep shortcuts to Workspace pages, but don't manage packages or exit
        // the whole application from a single document's command palette.
        entries.retain(|e| !matches!(e.cmd, Cmd::InstallPlugin | Cmd::RescanPlugins | Cmd::OpenContainer | Cmd::Exit));
        for entry in &mut entries {
            let label = match entry.cmd {
                Cmd::CloseProject => "File: Close editor",
                Cmd::ImportFile => "File: Import file as a version",
                Cmd::CompareWith => "Compare: Compare with…",
                Cmd::Projects => "Workspace: Projects",
                Cmd::NewWindow => "Workspace: Open projects",
                Cmd::NewProject => "Workspace: New project from a file",
                Cmd::NewChips => "Workspace: New project from LOW/HIGH chip files",
                Cmd::ImportProject => "Workspace: Import project",
                Cmd::Preferences => "Workspace: Settings",
                Cmd::Colours => "Workspace: Colours",
                Cmd::Backup => "Workspace: Back up the projects folder",
                Cmd::Plugins => "Workspace: Plugins",
                _ => continue,
            };
            entry.label = label.into();
        }
    }
    // A toggle's key belongs only beside the command it would perform now.
    let shown = grid.view.show;
    for entry in &mut entries {
        entry.action = match entry.cmd {
            Cmd::HiLo(_) => Some(Action::SwapByteOrder),
            Cmd::Show(Show::Current) => show_key(shown),
            Cmd::Show(to) if shown != to => show_key(to),
            Cmd::Columns(16) if grid.origin != 0 => None,
            _ => entry.action,
        };
    }

    for path in &app.settings.recent {
        if project.is_none_or(|p| p.root() != path) {
            entries.push(e(&format!("File: Open recent {}", path.display()), Cmd::OpenRecent(path.clone()), None));
        }
    }
    if let Some(p) = project {
        let versions = p.versions();
        let compared = app.compare.this_project_version();
        for (i, v) in versions.versions.iter().enumerate().rev() {
            // The ordinal distinguishes versions with the same name.
            let name = format!("{} ({})", v.name, i + 1);
            let work_from = Cmd::WorkFromVersion(v.version_id.clone());
            if availability.allows(&work_from) && v.version_id != versions.working_base_version_id {
                entries.push(e(&format!("Project: Work from version {name}"), work_from, None));
            }
            if compared != Some(v.version_id.as_str()) {
                entries.push(e(&format!("Compare: Compare with version {name}"), Cmd::CompareVersion(v.version_id.clone()), None));
            }
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_and_dispatch_recheck_selection_and_project_permissions() {
        use le_core::project::Project;
        let ctx = eframe::egui::Context::default();
        let dir = crate::services::extensions::tests::TempDir::new("command-readiness");
        let path = dir.0.join("File.ltproj");
        let mut app = crate::tests::app(&ctx);
        let has = |app: &EditorWindow, cmd: Cmd| entries(app).iter().any(|e| e.cmd == cmd);
        let selection = [Cmd::ClearSelection, Cmd::SaveSelection, Cmd::FindSelection];
        for cmd in &selection {
            assert!(!has(&app, cmd.clone()), "{cmd:?}");
        }
        assert!(has(&app, Cmd::Change));
        assert!(has(&app, Cmd::Paste));
        assert!(!has(&app, Cmd::MapList));
        assert!(!has(&app, Cmd::SavedDtcTable));
        assert!(!has(&app, Cmd::DefineMap));
        app.grid.select_ranges(vec![0..8]);
        for cmd in selection {
            assert!(has(&app, cmd.clone()), "{cmd:?}");
        }
        app.project = Some(Project::create(&path, "File", vec![0; 4096]).unwrap());
        assert!(has(&app, Cmd::DefineMap));
        app.session.managed = true;
        let managed = entries(&app);
        assert!(managed.iter().any(|e| e.cmd == Cmd::CloseProject && e.label == "File: Close editor"));
        assert!(managed.iter().any(|e| e.cmd == Cmd::NewWindow && e.label == "Workspace: Open projects"));
        assert!(!managed.iter().any(|e| matches!(e.cmd, Cmd::Exit | Cmd::InstallPlugin | Cmd::RescanPlugins)));
        app.session.managed = false;
        assert!(!has(&app, Cmd::DetectMaps));
        assert!(!has(&app, Cmd::IdentifyLocally));
        app.project = Some(Project::open_read_only(&path).unwrap());
        for cmd in [Cmd::Paste, Cmd::EditBytes, Cmd::Change, Cmd::DefineMap, Cmd::ImportMapList, Cmd::ImportFile] {
            assert!(!has(&app, cmd.clone()), "{cmd:?}");
        }
        app.run(&ctx, Cmd::EditBytes);
        assert!(!app.grid.editing);
        assert!(has(&app, Cmd::Copy));
        assert!(has(&app, Cmd::MapList));
        assert!(has(&app, Cmd::SavedDtcTable));
        assert!(!has(&app, Cmd::DtcTables));
        assert!(has(&app, Cmd::SaveSelection));
    }
}
