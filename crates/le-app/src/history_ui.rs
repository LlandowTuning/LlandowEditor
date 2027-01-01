//! The History window: the steps of an editor window's undo history, each with
//! what it touched and when, the step the file is at marked, the undone ones
//! greyed below it, and a click that moves the editor to any of them.
//!
//! An editor window has up to three places an undo can go:
//!
//! - its file's history ([`HexGrid::changes`]): byte edits and, outside
//!   Workspace, changes to map definitions. The title bar's Undo and the
//!   Undo key act on it, from the hex view, a map window and the compare window;
//! - in Workspace, the history of map definitions that every version window
//!   of one project shares (`Session::map_history`): the status bar's
//!   "Undo map". The Undo key never acts on it;
//! - a text field that has the keyboard, which keeps the key for its own typing.
//!
//! The list shows the first unless the user picks the second ([`Which`]), and
//! says what the key does at the moment ([`key_target`]). A click runs the
//! same Undo or Redo the command runs, once for each step in between, so a
//! refusal stops the move where a key press would have been refused.

use std::ops::Range;
use std::time::Instant;

use eframe::egui::{self, RichText};
use le_core::edit::{History, Jump, Step};
use le_core::project::Project;
use le_ui::dialog;

use crate::EditorWindow;
use crate::chrome::Cmd;
use crate::grid::{HexGrid, MapLabel};
use crate::keymap::Action;

/// Which of an editor window's histories is listed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Which {
    /// The file's own: what Undo and its key act on.
    #[default]
    File,
    /// The map definitions shared by every version window of the project.
    Maps,
}

/// Where the Undo key goes in an editor window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyTarget {
    /// A text field has the keyboard and undoes its own typing.
    TextField,
    /// The file's history.
    File,
}

/// What the Undo key acts on right now. The key handlers that take it (the hex
/// view's, a map table's and the compare window's) all leave it to a text field
/// that has the keyboard, and otherwise undo in the file's history.
pub(crate) fn key_target(ctx: &egui::Context) -> KeyTarget {
    if ctx.text_edit_focused() { KeyTarget::TextField } else { KeyTarget::File }
}

/// What a click in the window asks of the editor.
enum Ask {
    /// Have exactly this many steps of that history done.
    Jump(Which, usize),
    /// Show these bytes in the hex view.
    GoTo(usize),
}

/// What was worked out about one step, kept until the step changes.
#[derive(Default)]
struct Row {
    /// [`Step::id`] of the step this is about; 0 is no step.
    id: u64,
    /// How many bytes it changed, or what else a step without bytes changed.
    what: String,
    /// The first byte it changed.
    at: Option<usize>,
    /// The map those bytes are in, after a comma; empty outside every map.
    map: String,
}

#[derive(Default)]
pub(crate) struct HistoryPanel {
    pub(crate) open: bool,
    /// The history the user chose to see.
    chosen: Which,
    /// One per step shown so far, by its place in the history.
    rows: Vec<Row>,
    /// The rows of the list on screen in the last frame.
    visible: Range<usize>,
    /// The history and the place in it that the list last made sure to show.
    settled: Option<(Which, usize)>,
}

/// What a step touched: how many bytes, from where, and in which map. Counting
/// reads every byte of the step, so the answer is kept ([`HistoryPanel::row`]).
fn describe(step: &Step, labels: &[MapLabel]) -> Row {
    let Some(first) = step.first_offset() else {
        let what = if step.packs.is_empty() { "order of the packs" } else { "map definitions" };
        return Row { id: step.id(), what: what.to_string(), at: None, map: String::new() };
    };
    let bytes = step.changed_bytes();
    let last = step.patches.iter().map(|p| (p.offset + p.after.len()).saturating_sub(1)).max().unwrap_or(first);
    // The smallest map that holds the byte, as the hex view picks one under the cursor.
    let map_at = |at: usize| {
        labels.iter().filter(|l| l.contains(at) || l.axes.iter().any(|(axis, _)| axis.contains(&at))).min_by_key(|l| l.range.len())
    };
    let map = match (map_at(first), map_at(last)) {
        (Some(a), Some(b)) if (&a.pack_id, &a.map_id) == (&b.pack_id, &b.map_id) => format!(", {}", a.name()),
        (Some(map), _) | (None, Some(map)) => format!(", {} and more", map.name()),
        (None, None) => String::new(),
    };
    Row { id: step.id(), what: steps_of(bytes, "byte"), at: Some(first), map }
}

/// An offset as the hex view's address column has it at the moment.
fn place(grid: &HexGrid, at: usize) -> String {
    let label = grid.address_label(at as i64);
    // Logical addresses are on and no region has this byte.
    if label.starts_with('-') { format!("file offset {at:X}") } else { label }
}

/// How long ago, as coarsely as a list that is not redrawn every second can keep true.
fn age(made: Instant) -> String {
    match made.elapsed().as_secs() {
        0..60 => "now".to_string(),
        s @ 60..3600 => format!("{} min ago", s / 60),
        s => format!("{} h ago", s / 3600),
    }
}

impl HistoryPanel {
    pub(crate) fn new(open: bool) -> Self {
        Self { open, ..Default::default() }
    }

    /// The history listed for this editor window: the file's, unless the user
    /// chose the shared map definitions and the window has them.
    pub(crate) fn shown(&self, app: &EditorWindow) -> Which {
        if self.chosen == Which::Maps && shares_map_history(app) { Which::Maps } else { Which::File }
    }

    /// What is kept about step `index`, worked out the first time it is asked for.
    fn row(&mut self, index: usize, step: &Step, grid: &HexGrid) -> &Row {
        if self.rows.len() <= index {
            self.rows.resize_with(index + 1, Row::default);
        }
        if self.rows[index].id != step.id() {
            self.rows[index] = describe(step, &grid.map_labels);
        }
        &self.rows[index]
    }

    /// Draw the window. Returns what a click in it asked for.
    fn show(&mut self, ctx: &egui::Context, app: &EditorWindow) -> Option<Ask> {
        let which = self.shown(app);
        let shared = app.session.map_history.borrow();
        let history: &History = if which == Which::Maps { &shared } else { &app.grid.changes };
        let mut open = true;
        let mut ask = None;
        let content = ctx.content_rect();
        let place = (content.right_top() + egui::vec2(-470., 150.)).max(content.left_top());
        dialog::window(ctx, "History").open(&mut open).default_size([440., 380.]).min_width(300.).default_pos(place).show(ctx, |ui| {
            if shares_map_history(app) {
                ui.horizontal(|ui| {
                    for (choice, label, tip) in [
                        (Which::File, "This file", "The edits to this file: what Undo takes back"),
                        (Which::Maps, "Map definitions", "Changes to map definitions, shared by every open version of this project"),
                    ] {
                        if ui.selectable_label(which == choice, label).on_hover_text(tip).clicked() {
                            self.chosen = choice;
                        }
                    }
                });
            }
            ui.label(RichText::new(explain(ui.ctx(), app, which)).weak());
            let (done, total) = (history.len(), history.len() + history.redo_len());
            if total == 0 {
                ui.separator();
                ui.weak("Nothing has been done yet. Each change is listed here as you make it.");
                return;
            }
            dialog::heading(ui, &format!("Step {done} of {total}"));
            ui.separator();
            ask = self.list(ui, app, which, history);
        });
        self.open = open;
        ask
    }

    /// The steps, oldest first, after a row for the state before the first of them.
    fn list(&mut self, ui: &mut egui::Ui, app: &EditorWindow, which: Which, history: &History) -> Option<Ask> {
        let (done, total) = (history.len(), history.len() + history.redo_len());
        self.rows.truncate(total);
        let can_move = which == Which::Maps || crate::chrome::Availability::of(app).allows(&if done == 0 { Cmd::Redo } else { Cmd::Undo });
        let row_h = (ui.text_style_height(&egui::TextStyle::Body) + 4.).max(ui.spacing().interact_size.y);
        let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
        // Follow the place in the history when it moves out of sight, not on every click in view.
        if self.settled != Some((which, done)) {
            if self.settled.is_none_or(|(before, _)| before != which) || !self.visible.contains(&done) {
                let stride = row_h + ui.spacing().item_spacing.y;
                area = area.vertical_scroll_offset((done as f32 * stride - ui.available_height() * 0.5).max(0.0));
            }
            self.settled = Some((which, done));
        }
        let digits = total.to_string().len();
        let body = egui::TextStyle::Body.resolve(ui.style());
        let mono = egui::TextStyle::Monospace.resolve(ui.style());
        let (ink, weak, accent) = (ui.visuals().text_color(), ui.visuals().weak_text_color(), crate::theme::pal().accent);
        let mut ask = None;
        area.show_rows(ui, row_h, total + 1, |ui, range| {
            self.visible = range.clone();
            for index in range {
                // Row 0 is before the first step; row `n` is the file with step `n` done.
                let step = index.checked_sub(1).and_then(|i| history.step(i));
                let (name, details, at) = match step {
                    Some(step) => {
                        let row = self.row(index - 1, step, &app.grid);
                        let touched = match row.at {
                            Some(at) => format!("{} at {}{}", row.what, place(&app.grid, at), row.map),
                            None => row.what.clone(),
                        };
                        (step.label.as_str(), format!("{touched}  ·  {}", age(step.made())), row.at)
                    }
                    None => ("Start", "before the first step".to_string(), None),
                };
                let undone = index > done;
                // Spaces, not gaps, between the parts: a screen reader gets the same line.
                let mut job = egui::text::LayoutJob::default();
                job.append(&format!("{index:>digits$}  "), 12.0, egui::TextFormat::simple(mono.clone(), weak));
                job.append(name, 0.0, egui::TextFormat::simple(body.clone(), if undone { weak } else { ink }));
                job.append(&format!("    {details}"), 0.0, egui::TextFormat::simple(body.clone(), weak));
                let button = egui::Button::selectable(index == done, job).truncate().min_size(egui::vec2(ui.available_width(), row_h));
                let row = ui.add_enabled(can_move || index == done, button);
                if index == done {
                    ui.painter().circle_filled(row.rect.left_center() + egui::vec2(7.0, 0.0), 3.0, accent);
                }
                let state = match index.cmp(&done) {
                    std::cmp::Ordering::Less => format!("Click to undo {} and go back to here", steps_of(done - index, "step")),
                    std::cmp::Ordering::Equal => "The file is here".to_string(),
                    std::cmp::Ordering::Greater => {
                        format!("Undone. Click to redo {} and come back to here", steps_of(index - done, "step"))
                    }
                };
                // The whole line too: a narrow window cuts it short.
                let row = row
                    .on_hover_text(format!("{name}\n{details}\n\n{state}"))
                    .on_disabled_hover_text("This project is read-only, so nothing can be undone or redone.");
                if let Some(at) = at {
                    row.context_menu(|ui| {
                        if ui.button(format!("Show {} in the hex view", place(&app.grid, at))).clicked() {
                            ask = Some(Ask::GoTo(at));
                            ui.close();
                        }
                    });
                }
                if row.clicked() && index != done {
                    ask = Some(Ask::Jump(which, index));
                }
            }
        });
        ask
    }
}

/// "1 step", "3 steps".
fn steps_of(count: usize, one: &str) -> String {
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}

/// A Workspace editor of a writable project keeps map definitions in a history
/// of their own, as the status bar's "Undo map" has it.
fn shares_map_history(app: &EditorWindow) -> bool {
    app.session.managed && app.project.as_ref().is_some_and(Project::is_writable)
}

/// One or two sentences on which history this is and what Undo and its key do now.
fn explain(ctx: &egui::Context, app: &EditorWindow, which: Which) -> String {
    if which == Which::Maps {
        return "Changes to map definitions, for every open version of this project. \
                Undo and its key do not act on them: click a step, or use Undo map on the status bar."
            .to_string();
    }
    let what =
        if app.session.managed || app.project.is_none() { "Edits to this file." } else { "Edits to this file and its map definitions." };
    let key = crate::keymap::get(ctx).shortcut(Action::Undo);
    let undo = if key.is_empty() { "Undo".to_string() } else { format!("Undo ({key})") };
    match key_target(ctx) {
        KeyTarget::File => format!("{what} {undo} takes back the marked step."),
        KeyTarget::TextField => {
            format!("{what} {undo} takes back the marked step. A text field has the keyboard now, so the key undoes typing there.")
        }
    }
}

impl EditorWindow {
    /// The History window, while it is open, and what a click in it asked for.
    pub(crate) fn history_window(&mut self, ctx: &egui::Context) {
        if !self.tools.history.open {
            return;
        }
        // Definition changes of this frame are steps too.
        self.collect_map_history();
        let mut panel = std::mem::take(&mut self.tools.history);
        let ask = panel.show(ctx, self);
        let closed = !panel.open;
        self.tools.history = panel;
        match ask {
            Some(Ask::Jump(which, done)) => self.jump_history(ctx, which, done),
            Some(Ask::GoTo(at)) => self.grid.jump(at),
            None => {}
        }
        if closed {
            self.keep_history_open(false);
        }
    }

    /// Open or close the History window, and keep that for the next start.
    pub(crate) fn keep_history_open(&mut self, open: bool) {
        self.tools.history.open = open;
        self.settings.history_open = open;
        self.settings.save();
    }

    fn history_place(&self, which: Which) -> usize {
        match which {
            Which::File => self.grid.changes.len(),
            Which::Maps => self.session.map_history.borrow().len(),
        }
    }

    /// Move a history until exactly its first `done` steps are done: Undo or
    /// Redo as the command runs it, once for each step in between and all in
    /// this frame. A step that is refused ends the move there.
    pub(crate) fn jump_history(&mut self, ctx: &egui::Context, which: Which, done: usize) {
        let jump = match which {
            Which::File => self.grid.changes.steps_to(done),
            Which::Maps => self.session.map_history.borrow().steps_to(done),
        };
        let (redo, wanted) = match jump {
            Jump::Stay => return,
            Jump::Undo(count) => (false, count),
            Jump::Redo(count) => (true, count),
        };
        let mut moved = 0;
        while moved < wanted {
            let before = self.history_place(which);
            // Whatever is said after this is about this step.
            self.grid.note = None;
            match which {
                Which::File => self.run(ctx, if redo { Cmd::Redo } else { Cmd::Undo }),
                Which::Maps => self.undo_map_definition(redo),
            }
            if self.history_place(which) == before {
                break;
            }
            moved += 1;
        }
        let verb = if redo { "redone" } else { "undone" };
        if moved < wanted {
            // What the refused step said stays in sight, after how far the move got.
            let said = self.grid.note.take().or_else(|| self.maps.problem.clone().filter(|_| which == Which::Maps));
            let why = said.unwrap_or_else(|| "the next step was refused".into());
            self.grid.note = Some(format!("{verb}: {moved} of {}. {why}", steps_of(wanted, "step")));
        } else if wanted > 1 {
            self.grid.note = Some(format!("{verb}: {}", steps_of(wanted, "step")));
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectTarget;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use le_core::edit::Proposal;

    /// Six edits of two bytes each in a project, passed on as a frame does. Returns
    /// the file as it is with none, one, two… of them done.
    fn edited(app: &mut EditorWindow) -> Vec<Vec<u8>> {
        let mut states = vec![app.grid.image.data().to_vec()];
        for n in 0..6u8 {
            // Each one overlaps the one before, so the order of undoing matters.
            let p = Proposal::bytes(&app.grid.image, 0x10 + n as usize, &[0xA0 + n, 0xB0 + n], format!("edit {}", n + 1)).unwrap();
            app.grid.commit(p);
            assert!(app.pass_edits_to_project());
            states.push(app.grid.image.data().to_vec());
        }
        states
    }

    fn project_app(name: &str) -> (crate::services::extensions::tests::TempDir, EditorWindow) {
        let dir = crate::services::extensions::tests::TempDir::new(name);
        let root = dir.0.join("history.ltproj");
        drop(Project::create(&root, "History", vec![0; 4096]).unwrap());
        let mut app = crate::tests::app(&egui::Context::default());
        assert!(app.load_project(ProjectTarget::Open(root)));
        (dir, app)
    }

    fn working(app: &EditorWindow) -> Vec<u8> {
        app.project.as_ref().unwrap().working(0).unwrap().to_vec()
    }

    #[test]
    fn a_jump_back_and_forward_gives_the_bytes_the_keys_give() {
        let ctx = egui::Context::default();
        let (_dir, mut app) = project_app("history-jump");
        let states = edited(&mut app);
        // The keys: four undos, then three redos.
        for _ in 0..4 {
            app.grid.undo();
        }
        assert!(app.pass_edits_to_project());
        assert_eq!(app.grid.image.data(), &states[2][..]);
        for _ in 0..3 {
            app.grid.redo();
        }
        assert!(app.pass_edits_to_project());
        assert_eq!(app.grid.image.data(), &states[5][..]);
        app.grid.redo();
        assert!(app.pass_edits_to_project());
        // The same by a jump, as one frame's work.
        app.jump_history(&ctx, Which::File, 2);
        assert!(app.pass_edits_to_project());
        assert_eq!(app.grid.image.data(), &states[2][..]);
        assert_eq!(working(&app), states[2], "the project has what the window shows");
        assert_eq!((app.grid.changes.len(), app.grid.changes.redo_len()), (2, 4));
        assert_eq!(app.grid.note.as_deref(), Some("undone: 4 steps"));
        app.jump_history(&ctx, Which::File, 5);
        assert!(app.pass_edits_to_project());
        assert_eq!(app.grid.image.data(), &states[5][..]);
        assert_eq!(working(&app), states[5]);
        // A jump is so many undos: one of them can be taken back with the key.
        app.jump_history(&ctx, Which::File, 0);
        app.grid.redo();
        assert!(app.pass_edits_to_project());
        assert_eq!(working(&app), states[1]);
        // Past the end is the end, and where it is already is no move.
        app.jump_history(&ctx, Which::File, 99);
        app.jump_history(&ctx, Which::File, 6);
        assert!(app.pass_edits_to_project());
        assert_eq!(working(&app), states[6]);
    }

    #[test]
    fn a_new_edit_after_a_jump_back_drops_the_undone_steps() {
        let ctx = egui::Context::default();
        let (_dir, mut app) = project_app("history-branch");
        let states = edited(&mut app);
        app.jump_history(&ctx, Which::File, 2);
        assert!(app.pass_edits_to_project());
        let p = Proposal::bytes(&app.grid.image, 0x40, &[7], "another way").unwrap();
        app.grid.commit(p);
        assert!(app.pass_edits_to_project());
        let history = &app.grid.changes;
        assert_eq!((history.len(), history.redo_len()), (3, 0));
        let labels: Vec<&str> = (0..4).filter_map(|i| history.step(i)).map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["edit 1", "edit 2", "another way"]);
        // Nothing of the dropped steps comes back.
        app.jump_history(&ctx, Which::File, 6);
        assert!(app.pass_edits_to_project());
        let mut expected = states[2].clone();
        expected[0x40] = 7;
        assert_eq!(working(&app), expected);
    }

    #[test]
    fn the_list_is_the_history_the_undo_key_acts_on() {
        let mut app = crate::tests::app(&egui::Context::default());
        app.tools.history.open = true;
        for n in 0..3u8 {
            let p = Proposal::bytes(&app.grid.image, n as usize * 4, &[n + 1], format!("edit {}", n + 1)).unwrap();
            app.grid.commit(p);
        }
        let mut h = Harness::builder()
            .with_size([1200., 800.])
            .with_context_setup(crate::theme::apply)
            .build_ui_state(|ui, app: &mut EditorWindow| app.frame(ui, None), app);
        h.run_steps(3);
        h.get_by_label("Step 3 of 3");
        assert_eq!(h.state().tools.history.shown(h.state()), Which::File);
        // The hex view has the keyboard: the key takes back the marked step.
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(3);
        assert_eq!(h.state().grid.changes.len(), 2);
        h.get_by_label("Step 2 of 3");
        assert!(h.query_by_label_contains("takes back the marked step").is_some());
        // A text field has it: the key is the field's, and the window says so.
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::G);
        h.run_steps(3);
        assert_eq!(key_target(&h.ctx), KeyTarget::TextField);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(3);
        assert_eq!(h.state().grid.changes.len(), 2, "the file's history did not move");
        assert!(h.query_by_label_contains("A text field has the keyboard").is_some());
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        // A click on a row goes there: the start is every step undone.
        h.get_by_label_contains("before the first step").click();
        h.run_steps(3);
        assert_eq!((h.state().grid.changes.len(), h.state().grid.changes.redo_len()), (0, 3));
        assert_eq!(h.state().grid.image.changed_bytes(), 0);
        h.get_by_label("Step 0 of 3");
    }
}
