//! Split view: the open file shown twice, one pane above the other.
//!
//! Both panes are views of the one open document: one image, one undo history,
//! one queue of edits for the project. The active pane *is* the editor's grid,
//! so every command, dialog and key acts on it without knowing about panes. The
//! other pane's view is kept here and swapped into the grid only while that
//! pane is drawn (see `grid::views`). No bytes are copied.

use eframe::egui::{self, CursorIcon, Pos2, Rect, RichText, Sense, Stroke, Ui, UiBuilder, Vec2};

use crate::app::document::ImageSession;
use crate::grid::HexGrid;
use crate::grid::views::ViewState;
use crate::plot::Plot2D;

/// Height of the bar between the panes: the handle to drag, and Close.
const BAR_H: f32 = 22.0;
/// Height of the line above a pane that marks the active one.
const ACCENT_H: f32 = 2.0;
/// The least a pane keeps of the height when the divider is dragged.
const MIN_SHARE: f32 = 0.15;

pub(crate) struct SplitView {
    /// The view of the pane that is not active. The active one is the grid's own.
    parked: ViewState,
    /// That pane's 2D strip: its own window onto the file.
    plot: Plot2D,
    /// The image `plot` last drew, so a strip kept through a reload starts again.
    session: ImageSession,
    /// The pane that has the keys: 0 is the upper one, 1 the lower.
    active: usize,
    /// The upper pane's share of the height.
    share: f32,
}

impl SplitView {
    /// A second pane that starts as a copy of what the editor shows. The view
    /// the user had stays active, as the upper pane.
    pub(crate) fn open(grid: &HexGrid, plot: &Plot2D) -> Self {
        Self { parked: ViewState::like(grid), plot: second_plot(plot), session: grid.session, active: 0, share: 0.5 }
    }

    /// The lower pane is the active one. The project's saved view is the upper pane's.
    pub(crate) fn lower_active(&self) -> bool {
        self.active == 1
    }

    /// Make the other pane the active one. False while the mouse is in the middle
    /// of something in the active pane: that has to end where it began.
    pub(crate) fn switch(&mut self, grid: &mut HexGrid, plot: &mut Plot2D) -> bool {
        if grid.view_busy() {
            return false;
        }
        grid.leave_view();
        self.swap(grid, plot);
        self.active = 1 - self.active;
        true
    }

    /// Exchange the grid's view and plot with the ones kept here.
    fn swap(&mut self, grid: &mut HexGrid, plot: &mut Plot2D) {
        if self.session != grid.session {
            // Other bytes were loaded: the strip kept here was drawn for the old ones.
            self.session = grid.session;
            self.plot = second_plot(plot);
        }
        grid.swap_view(&mut self.parked);
        std::mem::swap(plot, &mut self.plot);
        // A compare link lays the other file's curve on the editor's plot,
        // whichever pane that is: it stays with the active one.
        std::mem::swap(&mut plot.other, &mut self.plot.other);
    }

    /// Draw both panes and the bar between them. True when Close was pressed.
    fn show(&mut self, ui: &mut Ui, grid: &mut HexGrid, plot: &mut Plot2D, show_plot: bool) -> bool {
        let full = ui.available_rect_before_wrap();
        let (panes, bar) = layout(full, self.share);
        let close = self.bar(ui, full, bar);

        // A press in the other pane makes it the active one, before the keys are
        // read and before anything is drawn, so the press itself lands in it.
        let other = panes[1 - self.active];
        let layer = ui.layer_id();
        let pressed = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
        // Not when a menu or a window lies over the pane: that press is theirs.
        if pressed.is_some_and(|at| other.contains(at) && ui.ctx().layer_id_at(at) == Some(layer)) {
            self.switch(grid, plot);
        }

        grid.handle_keys(ui);
        let revision = grid.image.revision();
        for (i, &rect) in panes.iter().enumerate() {
            let active = i == self.active;
            let lane = Rect::from_min_size(rect.min, Vec2::new(rect.width(), ACCENT_H));
            if active {
                ui.painter().rect_filled(lane, 0.0, crate::theme::pal().accent);
            }
            let body = Rect::from_min_max(Pos2::new(rect.left(), lane.bottom() + 1.0), rect.max);
            if !active {
                self.swap(grid, plot);
            }
            ui.scope_builder(UiBuilder::new().max_rect(body).id_salt(("split-pane", i)), |ui| {
                pane(ui, body, grid, show_plot.then_some(&mut *plot));
            });
            if !active {
                self.swap(grid, plot);
            }
        }
        // An edit made with the mouse in the lower pane was drawn too late for the upper one.
        if grid.image.revision() != revision {
            ui.ctx().request_repaint();
        }
        close
    }

    /// The bar on the divider: drag it to give one pane more room. True for Close.
    fn bar(&mut self, ui: &mut Ui, full: Rect, bar: Rect) -> bool {
        let p = crate::theme::pal();
        let handle = ui.interact(bar, ui.scope_id().with("split-bar"), Sense::drag());
        if handle.hovered() || handle.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
        }
        if handle.dragged() && handle.drag_delta().y != 0.0 {
            let room = (full.height() - BAR_H).max(1.0);
            self.share = (self.share + handle.drag_delta().y / room).clamp(MIN_SHARE, 1.0 - MIN_SHARE);
        }
        ui.painter().rect_filled(bar, 0.0, ui.visuals().faint_bg_color);
        let edge = Stroke::new(1.0, p.line);
        ui.painter().hline(bar.x_range(), bar.top() + 0.5, edge);
        ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, edge);
        let which = if self.active == 0 { "upper" } else { "lower" };
        let keys = crate::keymap::get(ui.ctx()).shortcut(crate::keymap::Action::OtherPane);
        let other = if keys.is_empty() { String::new() } else { format!("  ·  {keys}: other pane") };
        ui.scope_builder(UiBuilder::new().max_rect(bar.shrink2(Vec2::new(6.0, 1.0))).id_salt("split-bar-row"), |ui| {
            ui.spacing_mut().interact_size.y = BAR_H - 4.0;
            ui.spacing_mut().button_padding.y = 0.0;
            ui.horizontal_centered(|ui| {
                ui.label(RichText::new(format!("Split view  ·  the {which} pane is active{other}")).small().color(p.muted));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.small_button("Close").on_hover_text("Close the split view. The active pane's view stays").clicked()
                })
                .inner
            })
            .inner
        })
        .inner
    }
}

/// The strip of a new pane: the first one's window and switches, and nothing
/// worked out for it yet.
fn second_plot(plot: &Plot2D) -> Plot2D {
    let mut second = Plot2D::default();
    (second.span_cells, second.start) = (plot.span_cells, plot.start);
    (second.fit, second.hex_area, second.map_names) = (plot.fit, plot.hex_area, plot.map_names);
    second
}

/// The two panes and the bar between them.
fn layout(full: Rect, share: f32) -> ([Rect; 2], Rect) {
    let room = (full.height() - BAR_H).max(0.0);
    let upper_h = (room * share.clamp(MIN_SHARE, 1.0 - MIN_SHARE)).round();
    let upper = Rect::from_min_size(full.min, Vec2::new(full.width(), upper_h));
    let bar = Rect::from_min_size(Pos2::new(full.left(), upper.bottom()), Vec2::new(full.width(), BAR_H.min(full.height())));
    let lower = Rect::from_min_max(Pos2::new(full.left(), bar.bottom()), full.max);
    ([upper, lower], bar)
}

/// One pane: the hex view, with the 2D strip above it when that is shown. As
/// `plot::show_linked` lays them out, without reading the keys.
fn pane(ui: &mut Ui, rect: Rect, grid: &mut HexGrid, plot: Option<&mut Plot2D>) {
    match plot {
        Some(plot) => {
            let plot_h = (rect.height() * 0.3).clamp(60.0, 320.0).min(rect.height() * 0.5);
            let plot_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), plot_h));
            let grid_rect = Rect::from_min_max(Pos2::new(rect.left(), plot_rect.bottom() + 2.0), rect.max);
            plot.interact(ui, plot_rect, grid);
            grid.show_in(ui, grid_rect);
            plot.paint(ui, plot_rect, grid);
        }
        None => grid.show_in(ui, rect),
    }
}

/// The editor's views: one, or the two panes of the split view.
pub(crate) fn show(ui: &mut Ui, grid: &mut HexGrid, plot: &mut Plot2D, show_plot: bool, split: &mut Option<SplitView>) {
    match split {
        Some(s) => {
            if s.show(ui, grid, plot, show_plot) {
                *split = None;
            }
        }
        None => crate::plot::show_linked(ui, grid, show_plot.then_some(plot)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectTarget;
    use le_core::edit::Proposal;
    use le_core::project::Project;

    /// The risk that matters: an edit made while the second pane is the active
    /// one must go the one way every edit goes, into the project's working copy.
    #[test]
    fn an_edit_in_the_second_pane_reaches_the_working_copy_and_is_one_undo_step() {
        let dir = crate::services::extensions::tests::TempDir::new("split-edit");
        let root = dir.0.join("split.ltproj");
        drop(Project::create(&root, "Split", vec![0; 4096]).unwrap());
        let mut app = crate::tests::app(&egui::Context::default());
        assert!(app.load_project(ProjectTarget::Open(root)));
        let working = |app: &crate::EditorWindow| app.project.as_ref().unwrap().working(0).unwrap().to_vec();
        let draft = |app: &crate::EditorWindow| {
            let p = app.project.as_ref().unwrap();
            p.has_draft_changes(&p.versions().working_base_version_id)
        };
        assert!(!draft(&app));

        app.run(&egui::Context::default(), crate::chrome::Cmd::SplitView);
        app.run(&egui::Context::default(), crate::chrome::Cmd::OtherPane);
        assert!(app.split.as_ref().is_some_and(SplitView::lower_active));
        let session = app.grid.session;
        let p = Proposal::bytes(&app.grid.image, 0x80, &[0xC3, 0x5A], "typed in the lower pane").unwrap();
        app.grid.commit(p);
        assert!(app.pass_edits_to_project());
        assert_eq!(&working(&app)[0x80..0x82], &[0xC3, 0x5A], "the project has the edit");
        assert!(draft(&app), "the version has unsaved changes");
        assert_eq!((app.grid.changes.len(), app.grid.edits.len()), (1, 0), "one undo step, nothing left waiting");

        // Back in the upper pane it is the same document: same image, and Undo takes the edit back.
        app.run(&egui::Context::default(), crate::chrome::Cmd::OtherPane);
        assert!(!app.split.as_ref().unwrap().lower_active());
        assert_eq!(app.grid.session, session);
        assert_eq!(&app.grid.image.data()[0x80..0x82], &[0xC3, 0x5A]);
        app.run(&egui::Context::default(), crate::chrome::Cmd::Undo);
        assert!(app.pass_edits_to_project());
        assert_eq!(&working(&app)[0x80..0x82], &[0, 0], "the project has the undo too");
        assert_eq!(app.grid.changes.len(), 0);

        // Closing the split leaves one view and the same document.
        app.run(&egui::Context::default(), crate::chrome::Cmd::SplitView);
        assert!(app.split.is_none());
        assert_eq!(app.grid.session, session);
    }

    /// Drawn for real: a press in the lower pane makes it the active one and moves
    /// its cursor only, and the keys then go to it.
    #[test]
    fn a_press_in_the_other_pane_makes_it_active_and_leaves_the_first_where_it_was() {
        use egui_kittest::Harness;
        type State = (HexGrid, Plot2D, Option<SplitView>);
        let grid = HexGrid::new(le_core::Image::new((0..8192).map(|i| i as u8).collect()));
        let split = Some(SplitView::open(&grid, &Plot2D::default()));
        let mut h = Harness::builder()
            .with_size([1000.0, 700.0])
            .build_ui_state(|ui, (grid, plot, split): &mut State| show(ui, grid, plot, false, split), (grid, Plot2D::default(), split));
        h.run_steps(3);
        assert_eq!((h.state().0.cursor, h.state().2.as_ref().unwrap().active), (0, 0));

        let at = Pos2::new(300.0, 600.0);
        h.hover_at(at);
        h.run_steps(2);
        h.drag_at(at);
        h.run_steps(2);
        h.drop_at(at);
        h.run_steps(2);
        let (grid, _, split) = h.state();
        assert_eq!(split.as_ref().unwrap().active, 1, "the lower pane took over");
        let lower = grid.cursor;
        assert!(lower > 0, "its cursor is on the cell that was pressed");

        h.key_press(egui::Key::ArrowRight);
        h.run_steps(2);
        assert_eq!(h.state().0.cursor, lower + 1, "the keys go to the active pane");

        let (grid, plot, split) = h.state_mut();
        assert!(split.as_mut().unwrap().switch(grid, plot));
        assert_eq!(grid.cursor, 0, "the upper pane's cursor never moved");
        assert_eq!((grid.image.changed_bytes(), grid.changes.len()), (0, 0));
    }

    #[test]
    fn the_panes_and_the_bar_fill_the_area_without_overlap() {
        let full = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(800.0, 600.0));
        for share in [0.0, 0.5, 1.0] {
            let ([upper, lower], bar) = layout(full, share);
            assert_eq!((upper.top(), lower.bottom()), (full.top(), full.bottom()));
            assert_eq!((upper.bottom(), bar.bottom()), (bar.top(), lower.top()));
            assert!(upper.height() >= 80.0 && lower.height() >= 80.0, "{share}: neither pane can be dragged away");
        }
    }
}
