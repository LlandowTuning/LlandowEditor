//! A saved version found in the project library, put beside another one: to
//! compare the two, or as the donor of an Import changes. Both are opened in
//! editors of their own first, through the same path as any other open.
use super::*;

/// One version of a project, by where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedVersion {
    pub root: PathBuf,
    pub version: String,
    /// The memory to show, when one is asked for.
    pub element: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// `with` becomes side A of the compare window and `result` side B.
    Compare,
    /// Maps are taken from `result` and written into `with`.
    Donor,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub result: SavedVersion,
    /// `None` stands for the editor used last.
    pub with: Option<SavedVersion>,
    pub purpose: Purpose,
}

impl Windows {
    pub(super) fn pair_versions(&mut self, ctx: &egui::Context, from: u64, mut request: Request) {
        if !self.first.workspace.enabled {
            return;
        }
        let with = match &request.with {
            Some(with) => with.clone(),
            None => {
                let current = if from == 0 { self.pairing_target() } else { Some(from) };
                let Some(document) = current.and_then(|id| self.app(id)).and_then(|app| app.session.document.as_ref()) else {
                    self.first.report_problem("Open the project to work on in an editor first.".into());
                    return;
                };
                SavedVersion { root: document.root.clone(), version: document.version_id.clone(), element: None }
            }
        };
        request.with = Some(with.clone());
        if with.version == request.result.version && crate::app::session::same_path(&with.root, &request.result.root) {
            self.first.report_problem("That version is the one to put it beside. Choose another result.".into());
            return;
        }
        let Some(beside) = self.open_side(ctx, &with) else { return };
        let writable = self.app(beside).and_then(|app| app.session.document.as_ref()).is_some_and(|d| d.writable);
        if request.purpose == Purpose::Donor && !writable {
            self.first.report_problem("The open project is read-only, so nothing can be imported into it.".into());
            return;
        }
        let Some(found) = self.open_side(ctx, &request.result) else { return };
        let mut shown = request.result.element.as_ref().is_none_or(|element| self.show_memory(found, element));
        if let Some(element) = with.element.or_else(|| self.same_memory(beside, found)) {
            shown &= self.show_memory(beside, &element);
        }
        if !shown {
            // That editor says why. Two different memories are not put side by side.
            self.first
                .report_problem("An editor could not change to the result's memory. Finish what is open there, then try again.".into());
            return;
        }
        // An editor that was linked and changed memory has asked for its link to
        // end. End it now, so that the request does not take the link made below.
        self.end_stale_link();
        self.paired = Some((beside, found));
        let sides = match request.purpose {
            Purpose::Compare => [beside, found],
            Purpose::Donor => [found, beside],
        };
        if self.link.as_ref().is_none_or(|link| link.windows != sides) {
            self.link_editors(sides[0], sides[1]);
        }
        self.warn_of_drafts(sides);
        match request.purpose {
            Purpose::Compare => {
                self.compare_window.get_or_insert_with(Default::default).open = true;
                ctx.send_viewport_cmd_to(compare_viewport(), ViewportCommand::Focus);
            }
            Purpose::Donor => self.start_import(ctx, sides),
        }
        ctx.request_repaint();
    }

    /// The editor of `side`, opened if need be. `None` when that failed, which
    /// has been reported.
    fn open_side(&mut self, ctx: &egui::Context, side: &SavedVersion) -> Option<u64> {
        let id = self.open_document(ctx, side.root.clone(), Some(side.version.clone()));
        (id != 0).then_some(id)
    }

    fn shown_project(&self, id: u64) -> Option<(&Project, usize)> {
        let app = &self.others.iter().find(|o| o.id == id)?.app;
        Some((app.session_project(&self.projects)?, app.grid.element_index))
    }

    /// Whether `id` shows `element` in the end. A pending form can keep it on another memory.
    fn show_memory(&mut self, id: u64, element: &str) -> bool {
        let shown = |w: &Self| w.shown_project(id).and_then(|(p, i)| p.manifest().elements.get(i)).is_some_and(|e| e.element_id == element);
        if !shown(self) {
            self.select_open_memory(id, element, None);
        }
        shown(self)
    }

    /// The editor a result goes beside when no reference is named: the one
    /// used last. Putting a result beside an editor brings the result's window
    /// to the front, so while that is still the window used last, the next
    /// result goes beside the same editor and not beside the earlier result.
    pub(super) fn pairing_target(&self) -> Option<u64> {
        let open = |id: u64| self.others.iter().any(|o| o.id == id && o.app.session.document.is_some());
        match self.paired {
            Some((home, result)) if self.last_active == Some(result) && open(home) => Some(home),
            _ => self.last_active,
        }
    }

    /// The memory of `id`'s project that goes with the one `other` shows: the
    /// same one within a project, else the only one of the same name.
    fn same_memory(&self, id: u64, other: u64) -> Option<String> {
        let (mine, _) = self.shown_project(id)?;
        let (theirs, index) = self.shown_project(other)?;
        let wanted = theirs.manifest().elements.get(index)?;
        let same_project = mine.manifest().project_id == theirs.manifest().project_id;
        let mut found = mine.manifest().elements.iter().filter(|e| {
            if same_project { e.element_id == wanted.element_id } else { e.name.trim().eq_ignore_ascii_case(wanted.name.trim()) }
        });
        let only = found.next()?;
        found.next().is_none().then(|| only.element_id.clone())
    }

    /// The search read saved versions, but an open editor shows its own draft.
    fn warn_of_drafts(&mut self, sides: [u64; 2]) {
        let drafts: Vec<String> = self
            .others
            .iter()
            .filter(|o| sides.contains(&o.id))
            .filter_map(|o| o.app.session.document.as_ref())
            .filter(|d| d.dirty)
            .map(|d| format!("{} · {}", d.project, d.version))
            .collect();
        if let (false, Some(link)) = (drafts.is_empty(), self.link.as_mut()) {
            link.note = Some(format!("Unsaved edits are included: {}", drafts.join(", ")));
        }
    }

    /// The maps view with the donor as side A, where the maps are ticked and
    /// sent to Import changes. It is drawn in the donor's window.
    pub(super) fn start_import(&mut self, ctx: &egui::Context, [donor, recipient]: [u64; 2]) {
        // The link reads both images before the frame it is first drawn in.
        let colours = self.first.settings.colours.over(theme::Colours::for_theme(self.first.settings.theme));
        self.before_link(&colours);
        self.open_tools(donor);
        let title = self.app(recipient).map(|app| name_of(app)).unwrap_or_default();
        if let Some(tools) = &mut self.tools {
            tools.maps.note =
                Some(format!("Match or choose the maps in {title}, tick the ones to bring across, then choose Send to Import changes."));
        }
        // Do not leave the compare window over the one with the maps.
        if let Some(window) = &mut self.compare_window {
            window.open = false;
        }
        self.focus_editor(ctx, donor);
    }
}
