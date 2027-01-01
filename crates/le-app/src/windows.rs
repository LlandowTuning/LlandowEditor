//! One Workspace, a single owner for each project, and one native window per open draft.
//!
//! The desktop owns a single account and durable identification queue.
//! Every document window is a complete editor for a version:
//! ribbon, map list, hex view, 2D view, map windows, its own undo history and
//! journal. All of them run in this one process, so the launch check is made
//! once, and while it covers the first window the others are not drawn at all.
//!
//! Two windows can be linked for comparing (`link`): each shows its own file
//! with the other laid over it.

mod backup_gate;
mod closing;
mod documents;
mod import_close;
pub(crate) mod pairing;
mod positions;
mod saved_comparison;
mod searching;
mod sessions;
mod transfer;

use saved_comparison::Shadow;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui::{self, UiBuilder, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId};
use le_core::Image;
use le_core::project::Project;

use crate::app::placing::show_native;
use crate::grid::HexGrid;
use crate::plot::Plot2D;
use crate::{EditorWindow, ProjectTarget, theme};

/// What a window asks of the others.
#[derive(Debug, PartialEq)]
pub enum Ask {
    Exit,
    Colours,
    Backup,
    Workspace(crate::workspace::Page),
    Create(crate::app::start::Choice),
    NewProjectFrom(PathBuf),
    ImportOls(Vec<PathBuf>),
    Extracted(PathBuf, Vec<u8>),
    OpenVersion(PathBuf, String),
    OpenVersionElement(PathBuf, String, String, Option<Box<crate::browser::SavedMatches>>),
    /// Open a version at an address of one of its memories.
    OpenVersionAt(PathBuf, String, String, usize),
    /// The find window wants every open window's image.
    FindInWindows,
    /// Show the window with this image, at an address.
    /// The window, the image it showed and its revision when searched, and the address.
    GoToWindow(u64, crate::app::document::ImageSession, u64, usize),
    Sessions,
    ShowEditor(u64),
    CloseSelf,
    CloseWithoutSaving(crate::app::document::DocumentStamp),
    CloseEditor(u64),
    CloseProject(PathBuf),
    SyncEditor(u64, bool),
    SyncOffset(u64, i64),
    LinkEditor(u64),
    CompareEditors(u64, u64),
    /// Put a saved version found in the library beside another, opening both.
    PairVersions(Box<pairing::Request>),
    SaveProjectLog(Box<crate::project::logs::Write>),
    AttachmentsChanged(PathBuf),
    SaveProperties(PathBuf, std::collections::BTreeMap<String, String>),
    /// Another window: on this project, or on the project list.
    NewWindow(Option<PathBuf>),
    /// Compare this window's project with that one, opening it in a window of
    /// its own if it is not open.
    LinkWith(PathBuf),
    /// A command from this window's link bar.
    Link(crate::compare::link::Cmd),
    /// This window chose a version to compare with (its "Compare with"
    /// window holds it): show the two in the compare window.
    CompareSide,
}

/// The id, in a link, of the side that is no window: a version, read-only.
const SHADOW: u64 = u64::MAX;

struct Other {
    id: u64,
    app: EditorWindow,
    closing: bool,
    hovered: bool,
    placement: sessions::Placement,
}

pub struct Windows {
    application: std::rc::Rc<crate::app::application::Application>,
    pub first: EditorWindow,
    others: Vec<Other>,
    // No second open, lock or project cache. Sessions are lent exclusively for one UI pass.
    projects: HashMap<PathBuf, Project>,
    inbox: Option<crate::app::launch::Inbox>,
    additional_projects: Vec<PathBuf>,
    positions: positions::Positions,
    last_active: Option<u64>,
    /// The editor the last search result was put beside, and the editor of that result.
    paired: Option<(u64, u64)>,
    exit_requested: bool,
    closing: Option<closing::Batch>,
    /// The question asked before closing on a WinOLS import that is running.
    leaving: import_close::Leaving,
    sessions: Option<sessions::Manager>,
    next_id: u64,
    pub link: Option<crate::compare::link::Link>,
    /// The linked comparison's maps view and Import changes, once asked for.
    pub tools: Option<crate::compare::link::Tools>,
    /// Both linked projects in one window, one above the other.
    pub compare_window: Option<crate::compare::link_window::CompareWindow>,
    /// The version being compared with, when the link's other side is no window.
    shadow: Option<Shadow>,
    /// The references as last put into two linked windows' hex views.
    live_refs: [Option<saved_comparison::AppliedReference>; 2],
    first_hovered: bool,
    /// When the last frame started, to hold the frame rate in low performance mode.
    last_frame: Option<Instant>,
    /// When the main window last moved or changed size, until that is saved.
    moved: Option<Instant>,
}

fn compare_viewport() -> ViewportId {
    ViewportId::from_hash_of("lt-compare-window")
}

fn viewport_of(id: u64) -> ViewportId {
    if id == 0 { ViewportId::ROOT } else { ViewportId::from_hash_of(("lt-project-window", id)) }
}

fn same_project(app: &EditorWindow, root: &Path) -> bool {
    let same = |p: &Path| crate::app::session::same_path(p, root);
    app.session.document.as_ref().is_some_and(|d| same(&d.root))
        || app.project.as_ref().is_some_and(|p| same(p.root()))
        || matches!(&app.session.pending_project, Some(ProjectTarget::Open(p)) if same(p))
}

fn name_of(app: &EditorWindow) -> String {
    if let Some(d) = &app.session.document {
        return format!("{}  ·  {}{}", d.project, d.version, if d.dirty { " *" } else { "" });
    }
    if let Some(title) = app.standalone_title() {
        return title;
    }
    app.project.as_ref().map_or_else(|| "LlandowEditor".to_string(), |p| p.manifest().name.clone())
}

/// The project of a side of the link: a window's, or (the shadow side) the
/// project the version compared with belongs to.
fn project_of<'a>(
    projects: &'a HashMap<PathBuf, Project>,
    first: &'a EditorWindow,
    others: &'a [Other],
    shadow_owner: Option<u64>,
    id: u64,
) -> Option<&'a Project> {
    let app = |id: u64| if id == 0 { Some(first) } else { others.iter().find(|o| o.id == id).map(|o| &o.app) };
    if id == SHADOW {
        let owner = app(shadow_owner?)?;
        let this = owner.session_project(projects)?;
        return owner.compare.side_b.as_ref().map(|s| s.project(this));
    }
    app(id)?.session_project(projects)
}

fn linked_grid<'a>(first: &'a EditorWindow, others: &'a [Other], shadow: Option<&'a Shadow>, id: u64) -> Option<&'a HexGrid> {
    match id {
        SHADOW => shadow.map(|s| &s.grid),
        0 => Some(&first.grid),
        id => others.iter().find(|o| o.id == id).map(|o| &o.app.grid),
    }
}

fn pane(app: &mut EditorWindow, hovered: bool) -> crate::compare::link::Pane<'_> {
    crate::compare::link::Pane {
        writable: app.project.as_ref().map_or_else(|| app.session.document.as_ref().is_some_and(|d| d.writable), Project::is_writable),
        title: name_of(app),
        grid: &mut app.grid,
        plot: &mut app.plot,
        hovered,
    }
}

/// A further window's editor: nothing open, on the project list.
fn blank(ctx: &egui::Context, first: &EditorWindow) -> EditorWindow {
    let grid = HexGrid::new(Image::new(vec![0]));
    let timing = crate::Timing::new(first.timing.process_start, first.timing.vsync);
    let mut app = EditorWindow::new(
        ctx,
        grid,
        first.settings.clone(),
        timing,
        first.application.clone(),
        crate::services::plugins::PluginsWindow::detached(),
    );
    app.session.secondary = true;
    app.session.managed = first.workspace.enabled;
    app
}

impl eframe::App for Windows {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        crate::updates::refresh_plugins(ui.ctx(), &mut self.first.plugins);
        // Low performance mode (on by itself when every frame is drawn on the processor):
        // hold the frames to about 30 a second, and change at once rather than animate,
        // since an animation is a run of frames.
        let software = self.first.shell.about.drawing.as_ref().is_some_and(|d| d.software);
        let low = self.first.settings.low_performance.is_on(software) && self.first.timing.bench.is_none();
        self.first.shell.about.low_performance = low;
        let animation = if low { 0.0 } else { egui::Style::default().animation_time };
        if ui.ctx().global_style().animation_time != animation {
            ui.ctx().all_styles_mut(|s| s.animation_time = animation);
        }
        if low && let Some(wait) = self.last_frame.and_then(|t| crate::app::graphics::software_wait(t.elapsed())) {
            std::thread::sleep(wait);
        }
        self.last_frame = Some(Instant::now());
        // Windows opened since the last frame, when drawing with OpenGL.
        if self.first.shell.about.drawing.as_ref().is_some_and(|d| d.is_opengl()) {
            crate::app::graphics::fit_borderless_windows();
        }
        self.frame(ui, frame.info().cpu_usage);
        crate::app::placing::clear_of_chrome(ui.ctx());
        self.keep_window_place(ui.ctx());
    }
}

impl Windows {
    /// Keep where the main window stands for the next start, saved once it has
    /// rested for a second (or at once when the window is closing).
    fn keep_window_place(&mut self, ctx: &egui::Context) {
        if self.first.timing.bench.is_some() {
            return;
        }
        let settings = &mut self.first.settings;
        if let Some(place) = crate::app::placing::window_place(ctx, settings.window)
            && settings.window != Some(place)
        {
            settings.window = Some(place);
            self.moved = Some(Instant::now());
            ctx.request_repaint_after(std::time::Duration::from_millis(1100));
        }
        let closing = ctx.input(|i| i.viewport().close_requested());
        if self.moved.is_some_and(|t| closing || t.elapsed().as_secs() >= 1) {
            self.moved = None;
            settings.save();
        }
    }
}

impl Windows {
    pub fn new(first: EditorWindow) -> Windows {
        Windows {
            application: first.application.clone(),
            first,
            others: Vec::new(),
            projects: HashMap::new(),
            inbox: None,
            additional_projects: Vec::new(),
            positions: Default::default(),
            last_active: None,
            paired: None,
            exit_requested: false,
            closing: None,
            leaving: Default::default(),
            sessions: None,
            next_id: 1,
            link: None,
            tools: None,
            compare_window: None,
            shadow: None,
            live_refs: [None, None],
            first_hovered: false,
            last_frame: None,
            moved: None,
        }
    }

    /// How many windows are open.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn count(&self) -> usize {
        1 + self.others.len()
    }

    /// Window `id`'s editor.
    pub fn app(&mut self, id: u64) -> Option<&mut EditorWindow> {
        if id == 0 { Some(&mut self.first) } else { self.others.iter_mut().find(|o| o.id == id).map(|o| &mut o.app) }
    }

    fn ids(&self) -> Vec<u64> {
        std::iter::once(0).chain(self.others.iter().map(|o| o.id)).collect()
    }

    /// A side of the link's hex view.
    fn grid_of(&self, id: u64) -> Option<&HexGrid> {
        linked_grid(&self.first, &self.others, self.shadow.as_ref(), id)
    }

    /// Copy what a project keeps beside its bytes from one side of the link
    /// into side `into`: the text of the map under the cursor, or notes.
    fn copy_kept(&mut self, what: crate::compare::link::CopyWhat, into: usize) {
        let Some(link) = self.link.as_ref() else { return };
        let (from, to) = (link.windows[1 - into], link.windows[into]);
        let shift = link.shift(1 - into);
        let owner = self.shadow.as_ref().map(|s| s.owner);
        let roots = [from, to].map(|id| project_of(&self.projects, &self.first, &self.others, owner, id).map(Project::root));
        if roots[0].is_some() && roots[0] == roots[1] {
            self.link.as_mut().unwrap().note = Some("Both versions already share this project's maps and notes.".into());
            return;
        }
        if !self.acquire(to) {
            return;
        }
        let note = match what {
            crate::compare::link::CopyWhat::MapInfo => self.copy_map_info(from, to, 1 - into, shift, None),
            _ => self.copy_notes(from, to, shift),
        };
        self.park(to);
        if let Some(link) = self.link.as_mut() {
            link.note = Some(note);
        }
    }

    /// The text of the map under `from`'s cursor goes to the map at the same
    /// place of `to`; where `to` has no map there, it gets a copy of the
    /// definition. One undo step in `to`'s window.
    ///
    /// With `create` set, only the definition is made, and only where `to` has
    /// none; the folder goes with it when it is `Some(true)`.
    fn copy_map_info(&mut self, from: u64, to: u64, from_side: usize, shift: i64, create: Option<bool>) -> String {
        use le_core::maps::{Origin, Pack};
        if to == SHADOW {
            return "A saved version is read-only, so nothing can be copied into it.".to_string();
        }
        let Some(grid) = self.grid_of(from) else { return String::new() };
        let (cursor, width) = (grid.cursor, grid.view.mode.width());
        let Some(label) = grid.map_labels.iter().filter(|l| l.contains(cursor)).min_by_key(|l| l.range.len()) else {
            return "Nothing to copy: put the cursor in a map first".to_string();
        };
        let (pack_id, map_id) = (label.pack_id.clone(), label.map_id.clone());
        // Where the maps view matched it, else where the offset puts it.
        let shift = self.tools.as_ref().and_then(|t| t.map_under(from_side, cursor, width)).map_or(shift, |(_, s, _)| s);
        let owner = self.shadow.as_ref().map(|s| s.owner);
        // The map, and the value tables of its pack (the map may name one).
        let Some((source, source_tables)) =
            project_of(&self.projects, &self.first, &self.others, owner, from).and_then(|p| p.pack(&pack_id)).and_then(|p| {
                let mut tables = Pack::new("", Origin::User);
                tables.value_tables = p.value_tables.clone();
                tables.symbols = p.symbols.clone();
                p.map(&map_id).map(|m| (m.clone(), tables))
            })
        else {
            return "That map's definition could not be read".to_string();
        };
        let at = source.address as i64 + shift;
        let Some(app) = self.app(to) else { return String::new() };
        let title = name_of(app);
        let len = app.grid.image.len() as i64;
        let Some(project) = app.project.as_mut().filter(|p| p.is_writable()) else {
            return format!("{title} is read-only, so nothing can be copied into it.");
        };
        // Never choose between overlapping definitions on the user's behalf.
        let mut destinations = project
            .pack_list()
            .filter(|(_, enabled)| *enabled)
            .flat_map(|(p, _)| p.maps.iter().map(move |m| (p.pack_id.clone(), m)))
            .filter(|(_, m)| m.element_id == project.active_element().element_id && m.address as i64 == at)
            .map(|(p, m)| (p, m.map_id.clone()));
        let there = destinations.next();
        if destinations.next().is_some() {
            return "Several maps occupy that location. Choose the intended definition in Compare maps.".into();
        }
        drop(destinations);
        let (before, after, label) = match there {
            Some((pid, mid)) => {
                let Some(before) = project.pack(&pid).cloned() else { return String::new() };
                let mut after = before.clone();
                let mut after_tables = Pack::new("", Origin::User);
                after_tables.value_tables = after.value_tables.clone();
                let Some(map) = after.maps.iter_mut().find(|m| m.map_id == mid) else { return String::new() };
                let was = map.name.clone();
                map.name = source.name.clone();
                map.symbol = source.symbol.clone();
                map.description = source.description.clone();
                map.folder = source.folder.clone();
                map.unit = source.unit.clone();
                map.factor = source.factor;
                map.offset = source.offset;
                map.pre_offset = source.pre_offset;
                map.reciprocal = source.reciprocal;
                map.set_formula(source.formula.clone());
                map.precision = source.precision;
                map.value_texts = source.value_texts.clone();
                // The shared table goes with the text: this pack gets the table (or one equal to it).
                let mut named = [source.clone()];
                after_tables.adopt_tables(&source_tables, &mut named);
                let [named] = named;
                map.value_table = named.value_table;
                if map.value_table.is_some() {
                    map.value_texts.clear();
                }
                map.comment = source.comment.clone();
                for (mine, theirs) in [(&mut map.x_axis, &source.x_axis), (&mut map.y_axis, &source.y_axis)] {
                    mine.name = theirs.name.clone();
                    mine.unit = theirs.unit.clone();
                    mine.precision = theirs.precision;
                }
                after.value_tables = after_tables.value_tables;
                if after == before {
                    return format!("{title} already has the text of map {}", source.name);
                }
                let label = if was == source.name {
                    format!("copy the text of map {} at {at:X}", source.name)
                } else {
                    format!("copy the text of map {} onto {was} at {at:X}", source.name)
                };
                (Some(before), after, label)
            }
            None => {
                // The copy of the definition, moved to the shifted place (create-only).
                let element = project.active_element().element_id.clone();
                let Some(map) = transfer::place_copy(&source, shift, len, &element, create != Some(false)) else {
                    return format!("Map {} does not fit in {title} at this offset", source.name);
                };
                // A pack that is switched off shows nothing and takes no values.
                let before = project.pack_list().find(|(p, on)| *on && p.origin == Origin::User).map(|(p, _)| p.clone());
                let mut after = before.clone().unwrap_or_else(|| Pack::new("Copied maps", Origin::User));
                if !map.folder.is_empty() && !after.folders.contains(&map.folder) {
                    after.folders.push(map.folder.clone());
                }
                let label = format!("copy map {} to {at:X}", map.name);
                // The value table the map names comes with it.
                let mut copy = [map];
                after.adopt_references(&source_tables, &mut copy);
                let [map] = copy;
                after.maps.push(map);
                (before, after, label)
            }
        };
        app.maps.problem = None;
        if !app.maps.put_back(project, vec![(after.pack_id.clone(), Some(after.clone()))], None) {
            return app.maps.problem.clone().unwrap_or_else(|| "The copied map could not be saved.".into());
        }
        app.maps.undo_steps.push((
            label.clone(),
            vec![le_core::edit::PackChange { pack_id: after.pack_id.clone(), before, after: Some(after) }],
            None,
        ));
        format!("{title}: {label}")
    }

    /// The notes on `from`'s selection (else on the map under its cursor, else
    /// all of them) are added to `to`, moved by the offset.
    fn copy_notes(&mut self, from: u64, to: u64, shift: i64) -> String {
        if to == SHADOW {
            return "A saved version is read-only, so nothing can be copied into it.".to_string();
        }
        let Some(grid) = self.grid_of(from) else { return String::new() };
        let cursor = grid.cursor;
        let ranges = if grid.has_selection() {
            grid.full_selection().ranges(&grid.layout())
        } else {
            grid.map_labels
                .iter()
                .filter(|l| l.contains(cursor))
                .min_by_key(|l| l.range.len())
                .map(|l| l.layout.map_or_else(|| vec![l.range.clone()], |layout| layout.ranges()))
                .unwrap_or_default()
        };
        let of = if ranges.is_empty() {
            ""
        } else if grid.has_selection() {
            " on the selection"
        } else {
            " on that map"
        };
        // A version has the notes of its project; they are read from its window.
        let holder = if from == SHADOW {
            let owner = self.shadow.as_ref().map(|s| s.owner);
            let same = owner.is_some_and(|o| {
                let a = project_of(&self.projects, &self.first, &self.others, owner, SHADOW).map(|p| p.root().to_path_buf());
                let b = project_of(&self.projects, &self.first, &self.others, owner, o).map(|p| p.root().to_path_buf());
                a.is_some() && a == b
            });
            if !same {
                return "Open that project in its own window to copy its notes.".to_string();
            }
            owner.unwrap_or(0)
        } else {
            from
        };
        let Some(notes) = self.app(holder).map(|a| a.notes.touching(&ranges)) else { return String::new() };
        if notes.is_empty() {
            return format!("Nothing to copy: there are no notes{of}");
        }
        let Some(app) = self.app(to) else { return String::new() };
        let title = name_of(app);
        if !app.project.as_ref().is_some_and(Project::is_writable) {
            return format!("{title} is read-only, so nothing can be copied into it.");
        }
        let len = app.grid.image.len() as i64;
        let total = notes.len();
        let items: Vec<_> = notes
            .into_iter()
            .filter_map(|n| {
                let r = n.range();
                let (start, end) = (r.start as i64 + shift, r.end as i64 + shift);
                (start >= 0 && end <= len).then_some((start as usize..end as usize, n.text, n.kind))
            })
            .collect();
        let outside = total - items.len();
        let fitting = items.len();
        let added = app.notes.add_copies(items, app.project.as_mut());
        if let Some(problem) = app.notes.problem.clone() {
            return problem;
        }
        let mut note = format!("{title}: {added} note{} copied{of}", if added == 1 { "" } else { "s" });
        if fitting > added {
            note.push_str(&format!("; {} already there", fitting - added));
        }
        if outside > 0 {
            note.push_str(&format!("; {outside} outside the file at this offset"));
        }
        note
    }

    /// The two linked windows, each with a project, as the link's panes.
    fn panes<'a>(
        first: &'a mut EditorWindow,
        first_hovered: bool,
        others: &'a mut [Other],
        shadow: Option<&'a mut Shadow>,
        ids: [u64; 2],
    ) -> Option<[crate::compare::link::Pane<'a>; 2]> {
        if ids[0] == ids[1] {
            return None;
        }
        let mut found: [Option<crate::compare::link::Pane<'a>>; 2] = [None, None];
        let apps = std::iter::once((0, first, first_hovered)).chain(others.iter_mut().map(|o| (o.id, &mut o.app, o.hovered)));
        for (id, app, hovered) in apps {
            if app.project.is_none() && app.session.document.is_none() {
                continue;
            }
            if let Some(i) = ids.iter().position(|w| *w == id) {
                found[i] = Some(pane(app, hovered));
            }
        }
        if let (Some(i), Some(s)) = (ids.iter().position(|w| *w == SHADOW), shadow) {
            found[i] = Some(crate::compare::link::Pane {
                writable: false,
                title: s.title.clone(),
                grid: &mut s.grid,
                plot: &mut s.plot,
                hovered: false,
            });
        }
        let [a, b] = found;
        Some([a?, b?])
    }

    /// One frame of every window.
    pub fn frame(&mut self, ui: &mut egui::Ui, cpu_usage: Option<f32>) {
        let colours = self.first.settings.colours.over(theme::Colours::for_theme(self.first.settings.theme));
        self.end_stale_link();
        self.before_link(&colours);
        self.share_open_projects();

        self.first_hovered = ui.input(|i| i.pointer.has_pointer());
        self.first.render_frame(ui, cpu_usage);
        self.end_stale_link();

        // Nothing of any project is drawn while the launch check covers (never, without one).
        let login = self.first.plugins.awaiting_login();
        let covered = login || self.application.account().is_some_and(|a| a.covers());
        if covered && let Some(tools) = self.tools.as_mut() {
            tools.maps.set_provider(None);
        }
        // The maps view and Import changes are drawn in the window that asked for them.
        let tools_in = self.link.as_ref().zip(self.tools.as_ref()).map(|(l, t)| l.windows[t.home]);
        if let (Some(0), Some(tools), false) = (tools_in, self.tools.as_mut(), covered) {
            tools.show(ui.ctx());
        }
        let ctx = ui.ctx().clone();
        if !covered {
            self.lift_document(&ctx);
        }
        for index in 0..self.others.len() {
            if login {
                self.others[index].app.tools.agent.stop();
                continue;
            }
            if covered {
                let o = &mut self.others[index];
                o.app.cancel_hosted_imports();
                o.app.plugins.lock();
                o.app.tools.agent.stop();
                o.app.maps.disconnect_analyser();
                continue;
            }
            let id = self.others[index].id;
            if !self.acquire(id) {
                continue;
            }
            let o = &mut self.others[index];
            let builder = ViewportBuilder::default().with_title(format!("{}  —  LlandowEditor", name_of(&o.app))).with_decorations(false);
            show_native(&ctx, viewport_of(id), builder, egui::vec2(1280., 800.), egui::vec2(640., 360.), |ui, class| {
                if class != ViewportClass::EmbeddedWindow && ui.input(|i| i.focused) {
                    self.last_active = Some(id);
                }
                o.closing |= ui.input(|i| i.viewport().close_requested());
                o.hovered = class != ViewportClass::EmbeddedWindow && ui.input(|i| i.pointer.has_pointer());
                // Immediate viewports run in sequence. Lend each the live settings
                // and provider registry, leaving dialogs and jobs with their owner.
                // Only the main session updates the project and cursor to reopen.
                o.app.with_desktop_services(&mut self.first, |editor| {
                    ui.scope_builder(UiBuilder::new().id_salt(("lt-project-window", id)), |ui| editor.render_frame(ui, None));
                });
                if let (true, Some(tools)) = (tools_in == Some(id) && !o.app.session.unlink, self.tools.as_mut()) {
                    tools.show(ui.ctx());
                }
                if class != ViewportClass::EmbeddedWindow {
                    o.placement.update(ui.ctx());
                    crate::app::placing::clear_of_chrome(ui.ctx());
                }
            });
            self.park(id);
        }

        self.end_stale_link();
        if !covered {
            self.offer_goto(&ctx);
            self.compare_window_frame(&ctx, &colours);
            self.after_link(&ctx);
            self.run_asks(&ctx);
            if self.link.as_mut().is_some_and(crate::compare::link::Link::take_held_moved) {
                ctx.request_repaint();
            }
            self.show_sessions(&ctx);
            self.receive_launches(&ctx);
            self.sync_positions();
        }
        self.application.pump_with_projects(
            &ctx,
            std::iter::once(&mut self.first).chain(self.others.iter_mut().map(|o| &mut o.app)),
            &mut self.projects,
        );
        self.ask_about_running_import(&ctx);
        self.backup_frame(&ctx);
        // Comparison panes and linked copies can submit edits after an
        // editor's frame. Flush those too before any viewport goes away.
        if self.first.workspace.enabled {
            self.close_workspace_editors(&ctx);
        } else {
            self.flush_closing_windows(&ctx);
        }
        if self.others.iter().any(|o| o.closing) {
            self.retire_closed(&ctx);
        }
    }

    fn flush_closing_windows(&mut self, ctx: &egui::Context) {
        let closing_root = ctx.input(|i| i.viewport().close_requested());
        let exit = self.exit_requested || closing_root;
        self.remember_active(exit);
        let mut blocked = exit && !self.first.flush_document();
        for index in 0..self.others.len() {
            let other = &self.others[index];
            if !(exit || other.closing) {
                continue;
            }
            let id = other.id;
            let ok = self.acquire(id) && self.others[index].app.flush_document();
            self.park(id);
            if !ok {
                blocked |= exit;
                self.others[index].closing = false;
                ctx.send_viewport_cmd_to(viewport_of(id), ViewportCommand::CancelClose);
                self.focus_editor(ctx, id);
            }
        }
        if blocked {
            self.exit_requested = false;
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        } else if self.exit_requested && !closing_root {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    /// A viewport can now contain a different project. Drop the old link
    /// before applying queued compare edits to that replacement.
    fn end_stale_link(&mut self) {
        let Some(windows) = self.link.as_ref().map(|link| link.windows) else { return };
        let mut stale = false;
        for id in windows {
            if let Some(app) = self.app(id) {
                stale |= std::mem::take(&mut app.session.unlink);
            }
        }
        if stale {
            // The old shadow no longer owns the current grid. A new import
            // may already have chosen its own side B for the next link.
            self.shadow = None;
            for id in windows {
                if let Some(app) = self.app(id) {
                    app.asks.retain(|ask| !matches!(ask, Ask::Link(_)));
                }
            }
            self.unlink();
        }
    }

    /// The compare window of the linked windows, while it is open.
    fn compare_window_frame(&mut self, ctx: &egui::Context, colours: &theme::Colours) {
        let Some(link) = self.link.as_mut() else { return };
        let Some(cw) = self.compare_window.as_mut().filter(|cw| cw.open) else {
            // However it was closed, nothing takes the answer of its search now.
            link.compare_closed();
            return;
        };
        let owner = self.shadow.as_ref().map(|s| s.owner);
        let [Some(a), Some(b)] = link.windows.map(|id| project_of(&self.projects, &self.first, &self.others, owner, id)) else { return };
        link.bind_copy([a, b], true);
        if cw.layout.map_list {
            cw.prepare_maps(
                link.windows.map(|id| {
                    let project = project_of(&self.projects, &self.first, &self.others, owner, id)?;
                    let grid = linked_grid(&self.first, &self.others, self.shadow.as_ref(), id)?;
                    // A saved comparison is a snapshot with no unsaved edits.
                    // Two live editors of one project can have different draft bases.
                    let draft = if id == SHADOW {
                        None
                    } else {
                        let app = if id == 0 { &self.first } else { &self.others.iter().find(|o| o.id == id)?.app };
                        Some(
                            app.session
                                .document
                                .as_ref()
                                .map_or(project.versions().working_base_version_id.as_str(), |d| d.version_id.as_str()),
                        )
                    };
                    Some((project, grid, draft))
                }),
                link.offset,
                &self.first.settings.map_preferences,
            );
        }
        cw.set_references(link.windows.map(|id| {
            use crate::compare::link_window::ReferenceChoice;
            use crate::compare::side::{reference_label, reference_options};
            let project = project_of(&self.projects, &self.first, &self.others, owner, id)?;
            let app = |id: u64| if id == 0 { Some(&self.first) } else { self.others.iter().find(|o| o.id == id).map(|o| &o.app) };
            let current =
                if id == SHADOW { app(owner?)?.compare.side_b.as_ref()?.reference.clone() } else { app(id)?.compare.a_reference.clone() };
            let options = reference_options(project, true).into_iter().map(|r| (r.clone(), reference_label(&r, project))).collect();
            Some(ReferenceChoice { current, options })
        }));
        let Some(panes) = Self::panes(&mut self.first, self.first_hovered, &mut self.others, self.shadow.as_mut(), link.windows) else {
            return;
        };
        let title = format!("Compare: {}  ↔  {}  —  LlandowEditor", panes[0].title, panes[1].title);
        let builder = ViewportBuilder::default().with_title(title);
        let mut asks = Vec::new();
        let mut closed = false;
        let mut panes = Some(panes);
        show_native(ctx, compare_viewport(), builder, egui::vec2(1280., 900.), egui::vec2(640., 420.), |ui, _class| {
            if ui.input(|i| i.viewport().close_requested()) {
                closed = true;
            }
            let Some(panes) = panes.take() else { return };
            crate::help::key_in_own_window(ui.ctx(), crate::help::PageId::Compare);
            egui::CentralPanel::default().show(ui, |ui| {
                ui.scope_builder(UiBuilder::new().id_salt("lt-compare-window"), |ui| {
                    asks = cw.show(ui, link, panes, colours);
                });
            });
        });
        if closed {
            cw.open = false;
            link.compare_closed();
        }
        if std::mem::take(&mut cw.layout_changed) {
            self.first.settings.compare_window = cw.layout.clone();
            self.first.settings.save();
        }
        self.apply_compare_window_asks(asks, ctx);
    }

    /// Commands for the windows go through the side's window, as its own bar's do.
    fn apply_compare_window_asks(&mut self, asks: Vec<crate::compare::link_window::Ask>, ctx: &egui::Context) {
        let Some(link) = self.link.as_ref() else { return };
        let windows = link.windows;
        let shifts = [link.shift(0), link.shift(1)];
        for ask in asks {
            match ask {
                crate::compare::link_window::Ask::Link(side, cmd) => {
                    let id = if windows[side] == SHADOW { windows[1 - side] } else { windows[side] };
                    // The Compare maps box is drawn in that window, which can be behind this one.
                    let in_project_window = matches!(cmd, crate::compare::link::Cmd::Maps);
                    if let Some(app) = self.app(id) {
                        app.asks.push(Ask::Link(cmd));
                    }
                    if in_project_window {
                        ctx.send_viewport_cmd_to(viewport_of(id), ViewportCommand::Focus);
                    }
                }
                // A version has no window of its own: the window comparing with it
                // goes to the place that lines up with it.
                crate::compare::link_window::Ask::Goto(side, at) => {
                    let (id, at) =
                        if windows[side] == SHADOW { (windows[1 - side], at as i64 + shifts[side]) } else { (windows[side], at as i64) };
                    if let Some(app) = self.app(id) {
                        let last = app.grid.image.len().saturating_sub(1) as i64;
                        app.grid.jump(at.clamp(0, last) as usize);
                        ctx.send_viewport_cmd_to(viewport_of(id), ViewportCommand::Focus);
                    }
                }
                // A version's reference is kept by the window comparing with it.
                crate::compare::link_window::Ask::Reference(side, reference) => {
                    if windows[side] == SHADOW {
                        if let Some(b) = self.app(windows[1 - side]).and_then(|app| app.compare.side_b.as_mut()) {
                            b.reference = reference;
                        }
                    } else if let Some(app) = self.app(windows[side]) {
                        app.compare.a_reference = reference;
                    }
                }
            }
        }
    }

    /// Each linked window's right-click menu offers to show the cell in the
    /// compare window; one chosen is shown there.
    fn offer_goto(&mut self, ctx: &egui::Context) {
        let linked = self.link.as_ref().map(|l| l.windows);
        for id in self.ids() {
            let side = linked.and_then(|w| w.iter().position(|x| *x == id));
            let Some(app) = self.app(id) else { continue };
            app.grid.goto_other = side.map(|_| "Show {} in the compare window".to_string());
            let (Some(at), Some(side)) = (app.grid.goto_other_at.take(), side) else { continue };
            let layout = self.first.settings.compare_window.clone();
            self.compare_window
                .get_or_insert_with(|| crate::compare::link_window::CompareWindow::with_layout(layout, &self.first.maps.controls))
                .show_at(side, at);
            ctx.send_viewport_cmd_to(compare_viewport(), ViewportCommand::Focus);
        }
    }

    /// Each window's "Compare with" lists the projects open in the others.
    fn share_open_projects(&mut self) {
        if self.first.workspace.enabled {
            let mut open = Vec::with_capacity(self.others.len());
            let mut dialogs = Vec::new();
            self.first.workspace.files.clear();
            self.first.workspace.pair_target = self.pairing_target();
            for o in &self.others {
                let Some(mut d) = o.app.session.document.clone() else {
                    // Standalone binaries have a hex window but no project or draft.
                    if !o.app.source.is_empty() {
                        self.first.workspace.files.push(crate::workspace::OpenFile {
                            id: o.id,
                            colour: o.app.shell.chrome.window_colour,
                            source: o.app.source.clone(),
                            dirty: o.app.grid.image.changed_bytes() != 0,
                        });
                    }
                    continue;
                };
                d.sync = o.app.session.sync_position;
                d.row_filter_active = o.app.grid.row_filter_active();
                d.sync_offset = o.app.session.sync_offset;
                d.offset = o.app.grid.cursor;
                let maps = o.app.maps.desktop_dialogs(&d.version);
                if !maps.is_empty() {
                    dialogs.push((d.id, d.root.clone(), maps));
                }
                open.push(d);
            }
            let linked = self.link.as_ref().map(|l| l.windows);
            for id in self.ids() {
                let partner = linked.and_then(|w| w.iter().position(|x| *x == id).map(|i| w[1 - i]));
                let Some(app) = self.app(id) else { continue };
                app.maps.sibling_dialogs.clear();
                if let Some(document) = &app.session.document {
                    for (owner, root, maps) in &dialogs {
                        if *owner != id && *root == document.root {
                            app.maps.sibling_dialogs.extend_from_slice(maps);
                        }
                    }
                }
                app.workspace.editors.clone_from(&open);
                app.versions.open_editors.clone_from(&open);
                app.session.can_sync = (app.session.document.is_some() && open.len() > 1) || app.session.sync_position;
                app.compare.open_editors = open.iter().filter(|d| d.id != id).cloned().collect();
                app.compare.open_projects =
                    app.compare.open_editors.iter().map(|d| (d.root.clone(), d.project.clone(), partner == Some(d.id))).collect();
            }
            return;
        }
        let open: Vec<(u64, PathBuf, String)> = std::iter::once((0, &self.first))
            .chain(self.others.iter().map(|o| (o.id, &o.app)))
            .filter_map(|(id, app)| app.project.as_ref().map(|p| (id, p.root().to_path_buf(), p.manifest().name.clone())))
            .collect();
        let linked = self.link.as_ref().map(|l| l.windows);
        for id in self.ids() {
            let partner = linked.and_then(|w| w.iter().position(|x| *x == id).map(|i| w[1 - i]));
            let Some(app) = self.app(id) else { continue };
            app.compare.open_projects = open
                .iter()
                .filter(|(other, ..)| *other != id)
                .map(|(other, root, name)| (root.clone(), name.clone(), partner == Some(*other)))
                .collect();
        }
    }

    /// Before the windows are drawn: the linked ones get each other's
    /// colours, ticks and curve, and their bars.
    fn before_link(&mut self, colours: &theme::Colours) {
        let Some(windows) = self.link.as_ref().map(|l| l.windows) else { return };
        // A link ends when either window has gone, or has no project and is not opening one.
        let gone = windows.iter().any(|id| {
            *id != SHADOW
                && self.app(*id).is_none_or(|a| a.project.is_none() && a.session.document.is_none() && a.session.pending_project.is_none())
        });
        if gone || (windows.contains(&SHADOW) && !self.sync_shadow()) {
            self.unlink();
            return;
        }
        self.sync_live_references();
        let sync_offset = self.sync_delta(windows);
        let Some(link) = self.link.as_mut() else { return };
        link.sync_offset = sync_offset;
        let Some(panes) = Self::panes(&mut self.first, self.first_hovered, &mut self.others, self.shadow.as_mut(), windows) else { return };
        let views = [link.view(0, &panes), link.view(1, &panes)];
        let dialog_at = link.dialog_at;
        link.before(panes, colours);
        link.registry = self.first.plugins.services().checksum_registry();
        if let Some(tools) = self.tools.as_mut() {
            let owner = self.shadow.as_ref().map(|s| s.owner);
            if let (Some(a), Some(b)) = (
                project_of(&self.projects, &self.first, &self.others, owner, windows[0]),
                project_of(&self.projects, &self.first, &self.others, owner, windows[1]),
            ) {
                tools.maps.set_provider(self.first.services().filter(|_| self.first.online()));
                tools.prepare(link, [a, b], colours);
            }
        }
        for (id, mut view) in windows.into_iter().zip(views) {
            if id == SHADOW {
                continue;
            }
            if dialog_at != Some(id) {
                view.dialog = None;
            }
            let Some(app) = self.app(id) else { continue };
            // What is being typed into the offset box stays as typed.
            if let Some(old) = app.link.take().filter(|old| old.offset == view.offset) {
                view.offset_text = old.offset_text;
            }
            app.link = Some(view);
        }
    }

    /// After the windows were drawn: the window that moved leads the other.
    fn after_link(&mut self, ctx: &egui::Context) {
        let Some(link) = self.link.as_mut() else { return };
        if link.copying_in(crate::compare::link::CopyView::Editors) {
            let owner = self.shadow.as_ref().map(|s| s.owner);
            let [Some(a), Some(b)] = link.windows.map(|id| project_of(&self.projects, &self.first, &self.others, owner, id)) else {
                return;
            };
            link.bind_copy([a, b], false);
        }
        if let Some(tools) = self.tools.as_mut() {
            let projects =
                link.windows.map(|id| project_of(&self.projects, &self.first, &self.others, self.shadow.as_ref().map(|s| s.owner), id));
            let [Some(a), Some(b)] = projects else { return };
            tools.refresh_projects(link, [a, b]);
            let Some(panes) = Self::panes(&mut self.first, self.first_hovered, &mut self.others, self.shadow.as_mut(), link.windows) else {
                return;
            };
            let reports = tools.apply(link, panes);
            // A report is kept in the project Import changes wrote into.
            let into = link.windows[1 - tools.home];
            for r in reports {
                let project = if into == 0 {
                    self.first.project.as_mut()
                } else {
                    self.others.iter_mut().find(|o| o.id == into).and_then(|o| {
                        if let Some(d) = &o.app.session.document { self.projects.get_mut(&d.root) } else { o.app.project.as_mut() }
                    })
                };
                let result = match project.filter(|p| p.is_writable()) {
                    Some(p) => crate::compare::common::attach_report(p, &r.file_name, &r.text),
                    None => Err("That project cannot be written to.".into()),
                };
                if let Err(e) = &result {
                    link.note = Some(e.clone());
                }
                tools.import.saved(result);
            }
        }
        let Some(panes) = Self::panes(&mut self.first, self.first_hovered, &mut self.others, self.shadow.as_mut(), link.windows) else {
            return;
        };
        if !std::mem::take(&mut link.compare_shown) {
            link.availability(&panes, self.tools.as_ref());
        }
        if link.after_with(panes, self.tools.as_ref()) {
            ctx.request_repaint();
        }
        if link.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Open the maps view of the linked comparison from window `from`: its
    /// maps are listed, and looked for in the other project.
    fn open_tools(&mut self, from: u64) {
        let Some(link) = self.link.as_ref() else { return };
        let Some(home) = link.side(from) else { return };
        if let Some(tools) = self.tools.as_mut().filter(|t| t.home == home) {
            tools.maps.open = true;
            return;
        }
        let owner = self.shadow.as_ref().map(|s| s.owner);
        if let (Some(a), Some(b)) = (
            project_of(&self.projects, &self.first, &self.others, owner, link.windows[0]),
            project_of(&self.projects, &self.first, &self.others, owner, link.windows[1]),
        ) {
            self.tools = Some(crate::compare::link::Tools::open(link, home, [a, b]));
        }
    }

    fn unlink(&mut self) {
        self.tools = None;
        self.compare_window = None;
        let shadow = self.shadow.take();
        let live = std::mem::take(&mut self.live_refs);
        let Some(link) = self.link.take() else { return };
        for (side, id) in link.windows.into_iter().enumerate() {
            // Workspace parks the project before processing Unlink. Read its
            // current Original for this editor's memory without switching drafts.
            let original = live[side].as_ref().and_then(|_| {
                let project = project_of(&self.projects, &self.first, &self.others, None, id)?;
                let grid = self.grid_of(id)?;
                project.original(grid.element_index).map(<[u8]>::to_vec)
            });
            if let Some(app) = self.app(id) {
                app.link = None;
                crate::compare::link::clear(&mut app.grid, &mut app.plot);
                if let Some(original) = original {
                    app.grid.show_original_baseline(&original);
                }
            }
        }
        // The window that was comparing with a version measures against its Original again.
        if let Some(id) = shadow.map(|s| s.owner)
            && self.acquire(id)
        {
            if let Some(app) = self.app(id) {
                app.stop_comparing();
            }
            self.park(id);
        }
    }

    /// The window showing the project at `root`, if one does.
    fn window_of(&self, root: &Path) -> Option<u64> {
        if same_project(&self.first, root) {
            return Some(0);
        }
        self.others.iter().find(|o| same_project(&o.app, root)).map(|o| o.id)
    }

    /// Reuse a free colour only after its editor has closed. Neither focus nor
    /// changes in the order of the remaining windows affect their colours.
    fn register_editor(&mut self, mut app: EditorWindow) -> u64 {
        let first = usize::from(!self.first.workspace.enabled);
        let mut slot = first;
        while self.others.iter().any(|o| o.app.shell.chrome.window_colour.0 == slot) {
            slot += 1;
        }
        app.set_window_colour(slot);
        let id = self.next_id;
        self.next_id += 1;
        self.others.push(Other { id, app, closing: false, hovered: false, placement: Default::default() });
        id
    }

    /// Open another window: on `root`, or on the project list. A project that
    /// is open already has its window brought forward instead.
    pub fn open_window(&mut self, ctx: &egui::Context, root: Option<PathBuf>) -> u64 {
        if self.first.workspace.enabled {
            return match root {
                Some(path) => self.open_document(ctx, path, None),
                None => {
                    self.show_workspace(ctx, crate::workspace::Page::Projects);
                    0
                }
            };
        }
        if let Some(id) = root.as_deref().and_then(|r| self.window_of(r)) {
            ctx.send_viewport_cmd_to(viewport_of(id), ViewportCommand::Focus);
            return id;
        }
        let mut app = blank(ctx, &self.first);
        if let Some(root) = root {
            app.session.pending_project = Some(ProjectTarget::Open(root));
        }
        let id = self.register_editor(app);
        ctx.request_repaint();
        id
    }

    fn run_asks(&mut self, ctx: &egui::Context) {
        for from in self.ids() {
            let asks = self.app(from).map(|a| std::mem::take(&mut a.asks)).unwrap_or_default();
            for ask in asks {
                match ask {
                    Ask::Exit => self.exit_requested = true,
                    Ask::Colours => {
                        self.first.shell.prefs.open_at(crate::prefs_ui::Page::Colours);
                        self.show_workspace(ctx, crate::workspace::Page::Settings);
                    }
                    Ask::Backup => {
                        self.first.shell.prefs.open_at(crate::prefs_ui::Page::Backup);
                        self.show_workspace(ctx, crate::workspace::Page::Settings);
                    }
                    Ask::Workspace(page) => self.show_workspace(ctx, page),
                    Ask::Sessions => self.open_sessions(),
                    Ask::Extracted(path, bytes) => {
                        self.show_workspace(ctx, crate::workspace::Page::Projects);
                        self.first.new_from_extraction(path, bytes);
                    }
                    Ask::NewProjectFrom(path) => {
                        self.show_workspace(ctx, crate::workspace::Page::Projects);
                        if self.first.tools.new_project.is_some() || self.first.tools.incoming.is_some() {
                            self.first.report_problem("Finish the current import before starting another project.".into());
                        } else {
                            self.first.new_project_from(path);
                        }
                    }
                    Ask::ImportOls(paths) => {
                        self.show_workspace(ctx, crate::workspace::Page::Projects);
                        self.first.import_ols_projects(paths);
                    }
                    Ask::Create(choice) => {
                        self.show_workspace(ctx, crate::workspace::Page::Projects);
                        self.first.choose(choice);
                    }
                    Ask::OpenVersionElement(root, version, element, targets) => {
                        let id = self.open_document(ctx, root, Some(version));
                        if id != 0 {
                            self.select_open_memory(id, &element, targets);
                        }
                    }
                    Ask::OpenVersion(root, version) => {
                        if self.first.workspace.enabled {
                            self.open_document(ctx, root, Some(version));
                        } else if let Some(app) = self.app(from) {
                            // The synthetic benchmark shell has no Workspace.
                            if same_project(app, &root) || app.load_project(ProjectTarget::Open(root)) {
                                app.work_from_version(&version);
                            }
                        }
                    }
                    Ask::OpenVersionAt(root, version, element, at) => self.open_version_at(ctx, from, root, version, element, at),
                    Ask::FindInWindows => self.find_in_windows(ctx, from),
                    Ask::GoToWindow(id, session, revision, at) => self.go_to_window(ctx, from, id, (session, revision), at),
                    Ask::ShowEditor(id) => self.focus_editor(ctx, id),
                    Ask::CloseSelf => self.mark_close(from),
                    Ask::CloseWithoutSaving(stamp) => {
                        self.mark_close(from);
                        self.closing.get_or_insert_default().abandoned.insert(from, stamp);
                    }
                    Ask::CloseEditor(id) => self.mark_close(id),
                    Ask::CloseProject(root) => {
                        self.closing.get_or_insert_with(|| closing::Batch::project(root));
                    }
                    Ask::SyncEditor(id, on) => {
                        if let Some(app) = self.app(id) {
                            app.session.sync_position = on;
                        }
                    }
                    Ask::SyncOffset(id, offset) => {
                        if let Some(app) = self.app(id) {
                            app.session.sync_offset = offset;
                            ctx.request_repaint_of(viewport_of(id));
                        }
                    }
                    Ask::LinkEditor(id) => self.link_editors(from, id),
                    Ask::CompareEditors(a, b) => self.link_editors(a, b),
                    Ask::PairVersions(request) => self.pair_versions(ctx, from, *request),
                    Ask::SaveProjectLog(write) => self.save_project_log(&write),
                    Ask::AttachmentsChanged(root) => {
                        self.refresh_recording_lists(&root);
                        if let Some(browser) = &mut self.first.browser {
                            browser.project_changed(&root);
                        }
                    }
                    Ask::SaveProperties(path, values) => self.update_properties(&path, &values),
                    Ask::NewWindow(root) => {
                        self.open_window(ctx, root);
                    }
                    Ask::LinkWith(root) => {
                        let to = self.open_window(ctx, Some(root));
                        self.link_editors(from, to);
                    }
                    Ask::CompareSide => self.link_shadow(from),
                    Ask::Link(crate::compare::link::Cmd::Unlink) => self.unlink(),
                    Ask::Link(crate::compare::link::Cmd::CompareWindow) => {
                        if self.link.is_some() {
                            self.compare_window.get_or_insert_with(Default::default).open = true;
                            ctx.send_viewport_cmd_to(compare_viewport(), ViewportCommand::Focus);
                        }
                    }
                    Ask::Link(crate::compare::link::Cmd::Maps) => self.open_tools(from),
                    Ask::Link(crate::compare::link::Cmd::ShowOther) => {
                        match self.link.as_ref().and_then(|l| l.side(from).map(|s| l.windows[1 - s])) {
                            // A version has no window of its own: it is in the compare window.
                            Some(SHADOW) => {
                                self.compare_window.get_or_insert_with(Default::default).open = true;
                                ctx.send_viewport_cmd_to(compare_viewport(), ViewportCommand::Focus);
                            }
                            Some(other) => ctx.send_viewport_cmd_to(viewport_of(other), ViewportCommand::Focus),
                            None => {}
                        }
                    }
                    // A map's text and the notes are kept in the projects.
                    Ask::Link(crate::compare::link::Cmd::Copy(
                        what @ (crate::compare::link::CopyWhat::MapInfo | crate::compare::link::CopyWhat::Notes),
                        into,
                    )) => self.copy_kept(what, into.min(1)),
                    Ask::Link(crate::compare::link::Cmd::Search(
                        crate::compare::link::What::Map | crate::compare::link::What::MapName,
                        _,
                    )) if self.tools.is_none() => self.open_tools(from),
                    Ask::Link(crate::compare::link::Cmd::TransferApply(into, settings)) => self.apply_transfer(into.min(1), settings),
                    Ask::Link(cmd) => {
                        let Some(link) = self.link.as_mut() else { continue };
                        let Some(side) = link.side(from) else { continue };
                        let opens = matches!(cmd, crate::compare::link::Cmd::TransferValues(_));
                        if let Some(what) = match &cmd {
                            crate::compare::link::Cmd::Copy(what, _) => Some(what),
                            crate::compare::link::Cmd::TransferValues(_) => Some(&crate::compare::link::CopyWhat::Map),
                            _ => None,
                        } {
                            use crate::compare::link::CopyWhat;
                            let owner = self.shadow.as_ref().map(|s| s.owner);
                            let [Some(a), Some(b)] =
                                link.windows.map(|id| project_of(&self.projects, &self.first, &self.others, owner, id))
                            else {
                                continue;
                            };
                            link.registry = self.first.plugins.services().checksum_registry();
                            link.bind_copy([a, b], opens || (self.tools.is_none() && matches!(what, CopyWhat::Auto | CopyWhat::Map)));
                            if let Some(tools) = &mut self.tools {
                                tools.refresh_projects(link, [a, b]);
                            }
                        }
                        if let Some(panes) =
                            Self::panes(&mut self.first, self.first_hovered, &mut self.others, self.shadow.as_mut(), link.windows)
                        {
                            link.command(side, cmd, panes, self.tools.as_ref());
                        }
                        // The box is shown in the window that asked for it.
                        if opens && link.dialog.is_some() {
                            link.dialog_at = Some(from);
                        }
                    }
                }
                ctx.request_repaint();
            }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod service_tests;
#[cfg(test)]
mod workspace_tests;
