//! The compare ribbon owns side selection, navigation and layout. View
//! commands are shared with the main editor and applied after painting.
use super::{Ask, CompareLayout, CompareWindow, Pane, PaneView, Tab};
use crate::chrome::{Cmd, Ico, flat, group, hex_view, icon, large, semibold, small, stack};
use crate::grid::RightPane;
use eframe::egui::{self, Align2, FontId, Key, Pos2, Rect, RichText, Vec2};

impl CompareWindow {
    /// The window's ribbon, as the main window's: a Hex view tab with the hex
    /// view's usual commands (for the side last clicked, or both), and a
    /// Compare tab with how the window is laid out and what it draws.
    pub(super) fn ribbon(&mut self, ui: &mut egui::Ui, panes: &mut [Pane; 2], asks: &mut Vec<Ask>) {
        // The small buttons beside the tabs follow the Text size, as the commands do.
        crate::kit::scaled(le_ui::ribbon::scale(), || self.ribbon_at_scale(ui, panes, asks));
    }

    fn ribbon_at_scale(&mut self, ui: &mut egui::Ui, panes: &mut [Pane; 2], asks: &mut Vec<Ask>) {
        let p = crate::theme::pal();
        let k = le_ui::ribbon::scale();
        let mut layout = self.layout.clone();
        let mut commands = Vec::new();
        let full = ui.available_rect_before_wrap();
        // The tabs, and under them the card of commands: both grow with the text.
        let height = if layout.ribbon_collapsed { 2.0 + 24.0 * k } else { 22.0 + 78.0 * k };
        ui.painter().rect_filled(Rect::from_min_size(full.min, Vec2::new(full.width(), height)).expand2(Vec2::new(8.0, 4.0)), 0.0, p.band);

        self.ribbon_tabs(ui, panes, &mut layout);
        if !layout.ribbon_collapsed {
            let frame = egui::Frame::new()
                .fill(p.surface)
                .stroke(egui::Stroke::new(1.0, p.line))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(8, 3));
            frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::horizontal()
                    .id_salt("lw-ribbon")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| match self.tab {
                            Tab::View => self.view_tab(ui, &mut layout, &mut commands),
                            Tab::Compare => self.compare_tab(ui, panes, &mut layout, asks),
                        });
                    });
            });
        }
        ui.add_space(2.0);

        self.apply_view_commands(&commands);
        if layout != self.layout {
            self.layout = layout;
            self.layout_changed = true;
        }
    }

    fn command_sides(&self) -> std::ops::Range<usize> {
        if self.both { 0..2 } else { self.active..self.active + 1 }
    }

    pub(super) fn apply_view_commands(&mut self, commands: &[Cmd]) {
        for side in self.command_sides() {
            for cmd in commands {
                hex_view::apply(cmd, &mut self.grids[side], &mut self.plots[side]);
            }
        }
    }

    fn ribbon_tabs(&mut self, ui: &mut egui::Ui, panes: &mut [Pane; 2], layout: &mut CompareLayout) {
        let p = crate::theme::pal();
        let active = self.active;
        let k = le_ui::ribbon::scale();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(2.0, 0.0);
            for (tab, label) in [(Tab::View, "Hex view"), (Tab::Compare, "Compare")] {
                let width = ui.painter().layout_no_wrap(label.into(), semibold(12.5 * k), p.ink).size().x + 22.0 * k;
                let (resp, rect) = flat(ui, Vec2::new(width, 24.0 * k), false, true, label);
                let on = self.tab == tab;
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    label,
                    if on { semibold(12.5 * k) } else { FontId::proportional(12.5 * k) },
                    if on { p.ink } else { p.muted },
                );
                if on && !layout.ribbon_collapsed {
                    ui.painter().rect_filled(
                        Rect::from_center_size(Pos2::new(rect.center().x, rect.bottom() - 1.5), Vec2::new(width - 18.0 * k, 3.0)),
                        2.0,
                        p.accent,
                    );
                }
                if resp.double_clicked() {
                    layout.ribbon_collapsed = !layout.ribbon_collapsed;
                } else if resp.clicked() {
                    if on && layout.ribbon_collapsed {
                        layout.ribbon_collapsed = false;
                    }
                    self.tab = tab;
                }
                resp.on_hover_text("Double-click to hide or show the ribbon");
            }
            ui.add_space(10.0);
            ui.label(RichText::new("Commands for").small().color(p.muted));
            ui.add_space(4.0);
            for side in 0..2 {
                let name = format!("Side {}", ["A", "B"][side]);
                if crate::kit::mini_text(ui, ["A", "B"][side], &name, !self.both && active == side, true)
                    .on_hover_text(format!("The view commands change {} only: {}", ["A", "B"][side], panes[side].title))
                    .clicked()
                {
                    self.active = side;
                    self.both = false;
                }
            }
            if crate::kit::mini_text(ui, "Both", "Both sides", self.both, true)
                .on_hover_text("The view commands change both files' views. Undo, the maps and go to are for the side last clicked.")
                .clicked()
            {
                self.both = !self.both;
            }
            ui.add_space(8.0);
            let g = &mut *panes[active].grid;
            let (can_undo, can_redo) = (g.changes.can_undo(), g.changes.can_redo());
            let tip = |what: &str, label: Option<&str>| format!("{what} {} in {}", label.unwrap_or("the last change"), ["A", "B"][active]);
            let undo =
                crate::kit::mini(ui, icon::UNDO, "Undo", false, can_undo).on_hover_text(tip("Undo", g.changes.undo_label())).clicked();
            let redo =
                crate::kit::mini(ui, icon::REDO, "Redo", false, can_redo).on_hover_text(tip("Redo", g.changes.redo_label())).clicked();
            if undo || redo {
                g.changes.seal();
                if undo {
                    g.undo()
                } else {
                    g.redo()
                }
                self.grids[active].note = g.note.clone();
            }
        });
    }

    fn map_locations(&self, ui: &mut egui::Ui, layout: &mut CompareLayout) {
        let sides = self.command_sides();
        let any = sides.clone().any(|i| !self.grids[i].map_labels.is_empty());
        if large(
            ui,
            icon::LIST,
            "Map list",
            "Browse the map packs of the compared projects and jump to a map in either file.",
            layout.map_list,
            true,
        ) {
            layout.map_list = !layout.map_list;
            ui.ctx().request_repaint();
        }
        let shown = sides.clone().all(|i| layout.map_locations[i]);
        let tip = if any {
            "Show map ranges across the file and highlight them in hex and 2D. Click a marker above a pane to go to that map."
        } else {
            "No maps in the enabled map packs on the selected side."
        };
        if large(ui, icon::TABLE, "Map locations", tip, shown && any, any) {
            for i in sides.clone() {
                layout.map_locations[i] = !shown;
            }
        }
    }

    /// "Select missing maps" and "Select differing maps": select, in the list of
    /// the side the commands are for, every map the other project lacks or has
    /// with other values, so that one click picks what to transfer. They switch
    /// the lists on when they are off.
    fn select_commands(&mut self, ui: &mut egui::Ui, layout: &mut CompareLayout) {
        use crate::compare::link::map_state::MapState;
        let side = self.active;
        let (me, other) = (["A", "B"][side], ["A", "B"][1 - side]);
        let separate = !self.map_list.shared;
        stack(ui, |ui| {
            for (state, label, tip) in [
                (
                    MapState::Missing,
                    "Select missing maps",
                    format!("Select every map of {me} that {other} has no map for, in the list of {me}"),
                ),
                (
                    MapState::Differs,
                    "Select differing maps",
                    format!("Select every map of {me} that {other} has with other values, in the list of {me}"),
                ),
            ] {
                let tip = if separate {
                    tip
                } else {
                    "Two versions of one project share their maps: there is no other project to compare with".to_string()
                };
                if small(ui, icon::CHECK, label, &tip, false, separate) {
                    self.map_list.sides.select_state_soon(side, state);
                    layout.map_list = true;
                    ui.ctx().request_repaint();
                }
            }
        });
    }

    fn view_tab(&mut self, ui: &mut egui::Ui, layout: &mut CompareLayout, commands: &mut Vec<Cmd>) {
        let active = self.active;
        let grid = &self.grids[active];
        hex_view::zoom_controls(ui, grid.zoom, true, self.plots[active].shows_all(grid), commands);
        hex_view::format_controls(ui, &grid.view, hex_view::Host::Compare, commands);
        group(ui, "Reference", |ui| crate::chrome::reference::pause(ui, grid.image.reference_paused(), commands));
        let right = self.grids[active].right;
        group(ui, "Layout", |ui| {
            ui.vertical(|ui| {
                let mut columns = self.grids[active].columns;
                if crate::spin::columns(ui, &mut columns).on_hover_text("Cells per row").changed() {
                    commands.push(Cmd::Columns(columns));
                }
            });
            stack(ui, |ui| {
                for (pane, label) in [(RightPane::Ascii, "Text"), (RightPane::Bars, "Bars"), (RightPane::None, "Nothing")] {
                    if small(ui, icon::LIST, label, "What shows right of the cells", right == pane, true) {
                        commands.push(Cmd::RightPane(pane));
                    }
                }
            });
        });

        group(ui, "Maps", |ui| {
            self.map_locations(ui, layout);
            self.select_commands(ui, layout);
        });
        self.go_to_controls(ui);
    }

    fn go_to_controls(&mut self, ui: &mut egui::Ui) {
        let active = self.active;
        // These move one side; with Connect on the other follows.
        group(ui, "Go to", |ui| {
            let maps = !self.grids[active].map_labels.is_empty();
            stack(ui, |ui| {
                if small(ui, icon::UP, "Previous map", "Go to the previous map of the side last clicked", false, maps) {
                    self.grids[active].step_map(false);
                }
                if small(ui, icon::DOWN, "Next map", "Go to the next map of the side last clicked", false, maps) {
                    self.grids[active].step_map(true);
                }
                if small(ui, icon::OPEN, "Follow pointer", "Read the cursor cell as an address and go there  (F12)", false, true) {
                    self.grids[active].follow_pointer();
                }
            });
            ui.vertical(|ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let go = ui.add(
                        egui::TextEdit::singleline(&mut self.goto_text)
                            .hint_text("address")
                            .desired_width(70.0 * le_ui::ribbon::scale())
                            .font(egui::TextStyle::Monospace)
                            .margin(egui::Margin::symmetric(4, 3)),
                    );
                    go.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Go to address"));
                    let entered = go.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if (entered
                        || crate::kit::mini(ui, icon::GOTO, "Go", false, !self.goto_text.trim().is_empty())
                            .on_hover_text("Go to this address (hex) in the side last clicked")
                            .clicked())
                        && let Ok(at) = crate::maps_ui::props::parse_hex(self.goto_text.trim())
                    {
                        let g = &mut self.grids[active];
                        g.jump((at as usize).min(g.image.len().saturating_sub(1)));
                    }
                });
            });
        });
    }

    fn compare_tab(&mut self, ui: &mut egui::Ui, panes: &[Pane; 2], layout: &mut CompareLayout, asks: &mut Vec<Ask>) {
        let active = self.active;
        let sides = self.command_sides();
        let shown = self.layout.views[active];
        group(ui, "Panes", |ui| {
            stack(ui, |ui| {
                for (pane_view, mark, label, tip) in [
                    (PaneView::Hex, icon::GRID, "Hex view", "The hex view alone"),
                    (PaneView::Plot, icon::CHART, "2D view", "The 2D view alone"),
                    (PaneView::Both, icon::LIST, "Hex and 2D", "A 2D strip above the hex view"),
                ] {
                    if small(ui, mark, label, tip, shown == pane_view, true) {
                        for s in sides.clone() {
                            layout.views[s] = pane_view;
                        }
                    }
                }
            });
        });
        group(ui, "Arrange", |ui| {
            if large(ui, icon::LIST, "Stacked", "A above B, the connect bar a row between them", !layout.side_by_side, true) {
                layout.side_by_side = false;
            }
            if large(ui, icon::SWITCH, "Side by side", "A left of B, the connect bar a column between them", layout.side_by_side, true) {
                layout.side_by_side = true;
            }
        });
        group(ui, "Maps", |ui| {
            self.map_locations(ui, layout);
            stack(ui, |ui| {
                for side in 0..2 {
                    let any = !self.grids[side].map_labels.is_empty();
                    let tip = if any {
                        format!("Write the names of {}'s maps over their cells and in its 2D view", panes[side].title)
                    } else {
                        format!("{} has no maps", panes[side].title)
                    };
                    let available = any && layout.map_locations[side];
                    let tip = if any && !available { "Show map locations on this side first" } else { &tip };
                    if small(
                        ui,
                        Ico::Badge(["A", "B"][side]),
                        &format!("Names in {}", ["A", "B"][side]),
                        tip,
                        layout.map_names[side] && available,
                        available,
                    ) {
                        layout.map_names[side] = !layout.map_names[side];
                    }
                }
            });
        });
        let fit = self.plots[active].fit;
        group(ui, "2D view", |ui| {
            stack(ui, |ui| {
                if small(
                    ui,
                    icon::GRID,
                    "Hex area",
                    "Mark the visible hex range with a thin line above the 2D plot.",
                    layout.hex_area,
                    true,
                ) {
                    layout.hex_area = !layout.hex_area;
                }
                if small(ui, icon::CHART, "Fit values", "Scale the 2D view to the values in its window", fit, true) {
                    for s in 0..2 {
                        self.plots[s].fit = !fit;
                    }
                }
            });
        });
        group(ui, "Comparison", |ui| {
            if large(ui, icon::TABLE, "Maps…", "The maps of both files, matched and compared", false, true) {
                asks.push(Ask::Link(active, crate::compare::link::Cmd::Maps));
            }
            if large(ui, icon::NEW_WINDOW, "Project window", "Bring the project window of the side last clicked to the front", false, true)
            {
                asks.push(Ask::Goto(active, self.grids[active].cursor));
            }
            if large(ui, icon::CLOSE, "Stop comparing", "End the comparison and close this window", false, true) {
                asks.push(Ask::Link(active, crate::compare::link::Cmd::Unlink));
            }
        });
    }
}
