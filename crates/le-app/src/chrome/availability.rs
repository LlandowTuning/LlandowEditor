//! Command availability shared by the palette, ribbon and toolbars.
//! The snapshot only needs the state that changes what a command can do.
//! In particular, building a palette does not need to build the ribbon's
//! title, identification status or list of versions.

use super::Cmd;
use crate::EditorWindow;

#[derive(Default, Clone, Copy)]
pub(crate) struct Availability {
    pub(super) has_project: bool,
    pub(super) writable: bool,
    pub(super) has_selection: bool,
    pub(super) linked: bool,
    pub(super) comparing: bool,
    pub(super) can_detect: bool,
    pub(super) can_configure_scan: bool,
    pub(super) can_identify_locally: bool,
    pub(super) has_account: bool,
    pub(super) can_undo: bool,
    pub(super) can_redo: bool,
    pub(super) plain_hex: bool,
    pub(super) previous_map: bool,
    pub(super) next_map: bool,
    pub(super) pointer: bool,
}

impl Availability {
    pub(crate) fn of(app: &EditorWindow) -> Self {
        let grid = &app.grid;
        let mode = grid.view.mode;
        let writable = app.project.as_ref().is_some_and(|p| p.is_writable());
        Self {
            has_project: app.project.is_some(),
            writable,
            has_selection: grid.has_selection(),
            linked: app.link.is_some(),
            comparing: app.compare.side_b.is_some(),
            can_detect: writable && app.plugins.can_detect() && !app.plugins.is_running(),
            can_configure_scan: writable && !app.plugins.is_running() && app.plugins.can_configure_scan(),
            can_identify_locally: writable && app.identity.local.is_none() && app.has_local_identifiers(),
            has_account: app.application.has_account(),
            can_undo: grid.changes.can_undo(),
            can_redo: grid.changes.can_redo(),
            plain_hex: grid.view.is_plain_hex8(),
            previous_map: grid.map_labels.first().is_some_and(|m| m.range.start < grid.cursor),
            next_map: grid.map_labels.last().is_some_and(|m| m.range.start > grid.cursor),
            pointer: mode.width() > 1 && !mode.is_float() && le_core::address::pointer_at(grid.image.data(), grid.cursor, mode).is_ok(),
        }
    }

    pub(crate) fn allows(&self, cmd: &Cmd) -> bool {
        // An ordinary file without a project can still be edited in memory.
        let editable = !self.has_project || self.writable;
        match cmd {
            Cmd::Undo => editable && self.can_undo,
            Cmd::Redo => editable && self.can_redo,
            Cmd::EditBytes => editable && self.plain_hex,
            Cmd::Change | Cmd::AddNote | Cmd::Bookmark | Cmd::Paste => editable,
            Cmd::ClearSelection | Cmd::SaveSelection | Cmd::FindSelection | Cmd::PreviewSelection => self.has_selection,
            Cmd::Map(true) => self.next_map,
            Cmd::Map(false) => self.previous_map,
            Cmd::FollowPointer => self.pointer,
            Cmd::ProjectProperties
            | Cmd::Agent
            | Cmd::CloseProject
            | Cmd::OpenFolder
            | Cmd::Versions
            | Cmd::CompareWith
            | Cmd::CompareSeveral
            | Cmd::OpenVersionWindow(_)
            | Cmd::CompareVersion(_)
            | Cmd::ExportFile
            | Cmd::SaveAsOneFile
            | Cmd::Checksums
            | Cmd::SavedDtcTable
            | Cmd::ChangeReport
            | Cmd::MemoryExplorer
            | Cmd::ProjectToolbar
            | Cmd::Preflight
            | Cmd::MirrorReview
            | Cmd::MapList
            | Cmd::ItemSummary
            | Cmd::Patches
            | Cmd::MapManager => self.has_project,
            Cmd::DefineMap
            | Cmd::ImportMapList
            | Cmd::SimilarProjectMaps
            | Cmd::FileDefinitions
            | Cmd::SaveVersion
            | Cmd::ImportFile
            | Cmd::WorkFromVersion(_) => self.writable,
            Cmd::DetectMaps => self.writable && self.can_detect,
            Cmd::ScanSettings => self.writable && self.can_configure_scan,
            Cmd::IdentifyLocally => self.writable && self.can_identify_locally,
            Cmd::CompareMaps | Cmd::CompareWindow => self.linked,
            Cmd::StopComparing => self.linked || self.comparing,
            Cmd::DtcTables => self.has_project && self.has_account,
            Cmd::OpenContainer => self.has_account,
            _ => true,
        }
    }
}
