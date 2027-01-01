use super::*;
use crate::selection_look::{OUTLINE, Sides, distance};
use eframe::egui::{Painter, Response, Visuals};

struct RowTag<'a> {
    column: usize,
    text: &'a str,
    range: &'a std::ops::Range<usize>,
    accent: Color32,
}

impl HexGrid {
    /// Use a fixed gutter across the whole file, even when scrolling over a
    /// power of sixteen. Logical addresses still show at least eight digits.
    fn address_digits(&self) -> usize {
        let digits = |n: u64| (u64::BITS - n.leading_zeros()).div_ceil(4) as usize;
        if self.marks.logical {
            self.marks
                .addresses
                .spans()
                .iter()
                .filter(|span| span.offset.is_some())
                .map(|span| digits(span.start.saturating_add(span.length.saturating_sub(1))))
                .max()
                .unwrap_or(0)
                .max(ADDR_DIGITS)
        } else {
            digits(self.image.len().saturating_sub(1) as u64).max(6)
        }
    }

    /// Collect just the tags starting on this row. The leftmost cell can
    /// precede offset zero when the view is aligned to a map.
    fn row_tags<'a>(&'a self, row_off: i64, tags: &mut Vec<RowTag<'a>>) {
        tags.clear();
        let lo = row_off.max(0) as usize;
        let hi = (row_off + self.bytes_per_row() as i64).max(0) as usize;
        let column = |start: usize| (start as i64 - row_off) as usize / self.view.mode.width();
        let from = self.map_labels.partition_point(|l| l.range.start < lo);
        for label in self.map_labels[from..].iter().take_while(|l| l.range.start < hi) {
            tags.push(RowTag {
                column: column(label.range.start),
                text: &label.text,
                range: &label.range,
                accent: if label.potential { self.colours.potential } else { self.colours.map },
            });
        }
        if let Some(m) = self.active_map() {
            for (range, axis) in m.axes.iter().filter(|(r, _)| (lo..hi).contains(&r.start)) {
                tags.push(RowTag { column: column(range.start), text: axis, range, accent: self.colours.map_axis });
            }
        }
        // A shared axis or overlapping definitions must not print over one
        // another. Keep the first map in display order for a shared cell.
        tags.sort_by_key(|tag| tag.column);
        tags.dedup_by_key(|tag| tag.column);
    }

    /// The right-click menu of a cell: its address and value, notes and
    /// markers, and its map. `at` is the cell under the pointer. The 2D view
    /// shows the same menu for the cell under its pointer.
    pub fn context_menu(&mut self, response: &eframe::egui::Response, at: Option<usize>) {
        if response.secondary_clicked()
            && let Some(off) = at
        {
            // A right-click outside the selection moves to that cell, as a click would.
            if !self.sel.contains(&self.layout(), off) {
                self.clear_selection();
                self.move_cursor(off as i64, false);
            }
            self.menu_at = off;
        }
        let menu_at = self.menu_at;
        let map =
            self.map_at(menu_at).map(|l| (l.text.clone(), l.range.clone(), l.step, l.potential, self.source_packs.contains(&l.pack_id)));
        let mut request = None;
        let mut edge = None;
        let mut drag_map = false;
        let mark_state = self.mark_menu_state(menu_at);
        let mut mark_cmd = None;
        let mut went = None;
        response.context_menu(|ui| {
            if ui.button(format!("Copy address  {menu_at:X}")).clicked() {
                ui.ctx().copy_text(format!("{menu_at:X}"));
                ui.close();
            }
            let value = self.image.read(menu_at, self.view.mode).map(|raw| self.view.format_value(raw));
            if let Some(value) = value
                && ui.button(format!("Copy value  {value}")).clicked()
            {
                ui.ctx().copy_text(value);
                ui.close();
            }
            if let Some(label) = &self.goto_other
                && ui.button(label.replace("{}", &format!("{menu_at:X}"))).clicked()
            {
                went = Some(menu_at);
                ui.close();
            }
            if ui.add(eframe::egui::Button::new("Restore Original").shortcut_text("F11")).clicked() {
                self.run_op(Op::Original, Source::Current);
                ui.close();
            }
            if ui.add_enabled(self.image.reference().is_some(), eframe::egui::Button::new("Restore reference").shortcut_text("Shift+F11")).clicked() {
                self.run_op(Op::Reference, Source::Current);
                ui.close();
            }
            mark_cmd = mark_menu(ui, &mark_state);
            if mark_cmd.is_some() {
                ui.close();
            }
            if self.has_selection()
                && ui.button("Preview selection").on_hover_text("See these bytes as a table and graphs, without defining a map").clicked()
            {
                request = Some(Request::PreviewSelection);
            }
            ui.separator();
            match &map {
                Some((name, range, step, potential, source)) => {
                    if ui.button(format!("Open map \"{name}\"")).clicked() {
                        request = Some(Request::Map(MapCmd::Open, menu_at));
                    }
                    if self.can_edit_maps && *source && ui.button("Hide map").on_hover_text(crate::maps_ui::HIDE_MAP_TIP).clicked() {
                        request = Some(Request::Map(MapCmd::Dismiss, menu_at));
                    }
                    if self.can_edit_maps && !*source && *potential {
                        if ui.button("Confirm potential map").on_hover_text("This is a map: mark it checked").clicked() {
                            request = Some(Request::Map(MapCmd::Confirm, menu_at));
                        }
                        if ui.button("Dismiss potential map").on_hover_text("Not a map: take it out, and detection will not propose it again").clicked() {
                            request = Some(Request::Map(MapCmd::Dismiss, menu_at));
                        }
                    }
                    if ui.button("Show as map here").on_hover_text("Lay the hex view out as this map: its cell width, one map row per line, its factor, starting at its first cell").clicked() {
                        request = Some(Request::Map(MapCmd::ShowAsMap, menu_at));
                    }
                    if !*source && self.can_edit_maps {
                        ui.separator();
                        if ui
                            .button("Drag map")
                            .on_hover_text("Move the map with the mouse; click to set it down, Ctrl-click to duplicate it there, Esc to leave it. Alt-drag does the same for a map whose cells are selected")
                            .clicked()
                        {
                            drag_map = true;
                            ui.close();
                        }
                        for (start, text, tip) in [
                            (true, "Drag start", "Move where the map starts with the mouse; click to set it, Esc to leave it"),
                            (false, "Drag end", "Move where the map ends with the mouse; click to set it, Esc to leave it"),
                        ] {
                            if ui.button(text).on_hover_text(tip).clicked() {
                                edge = Some(EdgeDrag { start, from: range.clone(), step: *step, proposed: range.clone() });
                                ui.close();
                            }
                        }
                        ui.separator();
                        if !*potential && ui.button(format!("Delete map \"{name}\"…")).clicked() {
                            request = Some(Request::Map(MapCmd::Delete, menu_at));
                        }
                    }
                    // Properties last, as in WinOLS.
                    ui.separator();
                    if ui.button("Map properties…").clicked() {
                        request = Some(Request::Map(MapCmd::Properties, menu_at));
                    }
                }
                None => {
                    let label = crate::chrome::key_hints(ui)(crate::keymap::Action::DefineMap, "Define map here…");
                    if ui.add_enabled(self.can_edit_maps, eframe::egui::Button::new(label)).clicked() {
                        request = Some(Request::DefineMap);
                    }
                }
            }
            if request.is_some() {
                ui.close();
            }
        });
        if request.is_some() {
            self.request = request;
        }
        if went.is_some() {
            self.goto_other_at = went;
        }
        if let Some(c) = mark_cmd {
            self.run_mark_menu(c, &response.ctx);
        }
        // One at a time: a click must not set down a map and an edge together.
        if drag_map {
            self.edge_drag = None;
            self.drag_map_from_menu(menu_at);
        }
        if let Some(e) = edge {
            self.cancel_map_drag();
            self.note = Some(format!(
                "{}: move the mouse to where the map {}, click to set it, Esc to leave it",
                if e.start { "Drag start" } else { "Drag end" },
                if e.start { "starts" } else { "ends" }
            ));
            self.edge_drag = Some(e);
        }
    }

    /// Paint the visible rows and handle pointer input.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn show(&mut self, ui: &mut Ui) {
        let rect = ui.available_rect_before_wrap();
        self.show_in(ui, rect);
    }

    /// As `show`, in a rectangle chosen by the caller.
    pub fn show_in(&mut self, ui: &mut Ui, rect: Rect) {
        // A held peek key changes what this paint shows and nothing else: the
        // view the toggles set is back before anything outside reads it.
        let toggled = self.view.show;
        if let Some(peek) = self.peek.take() {
            self.view.show = peek;
        }
        #[cfg(test)]
        {
            self.painted_show = self.view.show;
        }
        self.paint_in(ui, rect);
        self.view.show = toggled;
    }

    fn paint_in(&mut self, ui: &mut Ui, rect: Rect) {
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let painter = ui.painter().with_clip_rect(rect);

        // Ctrl+wheel over the view zooms, keeping the top row where it is.
        if response.hovered() {
            let z = ui.input(|i| if i.modifiers.command || i.modifiers.ctrl { i.zoom_delta() } else { 1.0 });
            if z != 1.0 {
                self.set_zoom(self.zoom * z);
            }
        }
        self.poll_classes(Some(ui.ctx()));
        self.follow_differences();
        let m = self.metrics(ui, rect);
        let pal = Palette::new(ui.visuals(), self.colours, self.cell_tint.is_some());
        painter.vline(m.addr_right + m.gap * 0.5, rect.y_range(), ui.visuals().widgets.noninteractive.bg_stroke);

        if response.hovered() {
            self.wheel(ui);
        }
        let max_scroll = self.max_scroll();
        self.scroll_px = self.scroll_px.clamp(0.0, max_scroll);
        let total_px = self.total_rows() as f64 * m.row_h as f64;
        let thumb_h = ((rect.height() as f64 * rect.height() as f64 / total_px.max(1.0)) as f32)
            // A panel squeezed below the thumb's least height (for a frame, as the
            // File backstage closes) must not make the bounds cross.
            .clamp(24.0, rect.height().max(24.0));

        let pointer = self.pointer(ui, &response, &m, max_scroll, thumb_h);
        let hovered_cell = self.hovered_cell(&response, pointer, &m);
        self.follow_edge_drag(ui, hovered_cell, m.w);
        self.follow_map_drag(ui, hovered_cell);
        self.paint_rows(ui.visuals(), &painter, &response, &m, &pal, pointer, hovered_cell);
        self.context_menu(&response, hovered_cell);
        self.paint_overview(ui.visuals(), &painter, &m, &pal, max_scroll, thumb_h);
        self.note_tooltip(&response, hovered_cell);
        self.bookmark_tooltip(&response, hovered_cell);
        self.changed_tooltip(&response, hovered_cell, m.w);
    }

    /// Fonts, sizes and the x positions of the view's columns for this frame,
    /// also kept on the grid where other code needs them.
    fn metrics(&mut self, ui: &Ui, rect: Rect) -> Metrics {
        let font = FontId::monospace(FONT_SIZE * self.zoom);
        let addr_font = FontId::monospace(12.0 * self.zoom);
        let tag_font = FontId::proportional((10.0 * self.zoom).max(8.0));
        let (char_w, text_h, addr_char_w, tag_h) = ui
            .fonts_mut(|f| (f.glyph_width(&font, '0'), f.row_height(&font) + 2.0, f.glyph_width(&addr_font, '0'), f.row_height(&tag_font)));
        // With maps defined, each row gets a lane above its values for their
        // names, so a name never covers a value.
        let names = self.map_locations && self.map_names && !self.map_labels.is_empty();
        let lane = if names { tag_h.ceil() } else { 0.0 };
        self.tag_lane = lane;
        let row_h = text_h + lane;
        if self.row_h != row_h {
            // Keep the same row at the top when the row height changes.
            let top = self.scroll_px / self.row_h.max(1.0) as f64;
            self.scroll_px = top * row_h as f64;
        }
        self.row_h = row_h;
        self.view_h = rect.height();

        let digits = self.view.cell_chars();
        let cell_w = (digits as f32 + CELL_GAP) * char_w;
        // Cells reach half a gap either side of their text.
        let half_gap = CELL_GAP * char_w * 0.5;
        let addr_digits = self.address_digits();
        let addr_right = rect.left() + 3.0 + addr_digits as f32 * addr_char_w;
        let gap = addr_char_w.max(6.0);
        let hex_x = addr_right + gap + half_gap;
        let divider_x = hex_x + self.columns as f32 * cell_w - half_gap * 0.5;
        self.divider_x = divider_x;
        self.hex_x = hex_x;
        self.cell_w = cell_w;
        self.half_gap = half_gap;
        self.view_top = rect.top();
        self.view_right = rect.right();
        Metrics {
            rect,
            track: Rect::from_min_max(Pos2::new(rect.right() - SCROLLBAR_W, rect.top()), rect.right_bottom()),
            font,
            addr_font,
            tag_font,
            char_w,
            text_h,
            lane,
            row_h,
            names,
            w: self.view.mode.width(),
            digits,
            plain: self.view.is_plain_hex8(),
            bpr: self.bytes_per_row(),
            cell_w,
            half_gap,
            addr_digits,
            addr_right,
            gap,
            hex_x,
            divider_x,
            ascii_x: divider_x + char_w,
            pane: self.right,
        }
    }

    /// The first row on screen and the y of its top edge.
    fn first_row(&self, m: &Metrics) -> (usize, f32) {
        let first_row = (self.scroll_px / m.row_h as f64).floor() as usize;
        let y0 = m.rect.top() - (self.scroll_px - first_row as f64 * m.row_h as f64) as f32;
        (first_row, y0)
    }

    /// The mouse wheel over the view.
    fn wheel(&mut self, ui: &Ui) {
        // Shift+wheel steps the selected values, a notch a step, as `+` and
        // `-` do; Alt+wheel zooms, as Ctrl+wheel does. Otherwise the wheel scrolls.
        let (step, zoom, wheel, now) = ui.input(|i| {
            let (mut step, mut zoom) = (0.0f32, 0.0f32);
            for e in &i.events {
                if let Event::MouseWheel { unit, delta, modifiers, .. } = e {
                    // egui may report Shift+wheel as sideways, so take either.
                    let notches = match unit {
                        eframe::egui::MouseWheelUnit::Point => (delta.x + delta.y) / 50.0,
                        _ => delta.x + delta.y,
                    };
                    if modifiers.alt || i.modifiers.alt {
                        zoom += notches;
                    } else if modifiers.shift || i.modifiers.shift {
                        step += notches;
                    }
                }
            }
            (step, zoom, i.smooth_scroll_delta(), i.time)
        });
        if step != 0.0 || zoom != 0.0 {
            // egui spreads a notch over a few frames: none of it scrolls.
            self.wheel_until = now + 0.3;
        }
        if zoom != 0.0 {
            self.set_zoom(self.zoom * ZOOM_STEP.powf(zoom));
        }
        if step != 0.0 {
            self.step_wheel += step;
            let whole = self.step_wheel.trunc();
            if whole != 0.0 {
                self.step_wheel -= whole;
                let by = crate::keymap::get(ui.ctx()).step;
                self.run_op(Op::Step(by * whole as i64), Source::Current);
            }
        }
        if now >= self.wheel_until && wheel.y != 0.0 {
            self.scroll_by(-wheel.y as f64);
        }
    }

    /// Presses, drags and releases: the scrollbar, the column divider, whole
    /// rows from the address column and cell selection. Returns the pointer.
    fn pointer(&mut self, ui: &Ui, response: &Response, m: &Metrics, max_scroll: f64, thumb_h: f32) -> Option<Pos2> {
        let (rect, track, row_h) = (m.rect, m.track, m.row_h);
        // Track the press itself, not egui's drag threshold: a selection must start at the
        // cell that was pressed, even if the pointer moves several cells before the next frame.
        let (pressed, down, shift, ctrl_click, alt, pointer) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.modifiers.shift,
                i.modifiers.command || i.modifiers.ctrl,
                i.modifiers.alt,
                i.pointer.interact_pos(),
            )
        });
        let in_addr = |p: Pos2| p.x < m.hex_x - m.half_gap;
        // The divider between the cells and the right pane sets the column count by dragging.
        let near_divider = |p: Pos2| (p.x - m.divider_x).abs() <= 4.0 && p.x < track.left();
        if response.hovered() && (self.dragging_divider || pointer.is_some_and(near_divider)) {
            ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::ResizeHorizontal);
        }
        let hovered = self.hovered_cell(response, pointer, m);
        if pressed && response.contains_pointer() && self.edge_drag.is_none() && self.map_drag.is_none() {
            match pointer {
                Some(p) if track.contains(p) && shift => {
                    // Shift+click on the overview bar: the nearest difference around that point.
                    let len = self.image.len();
                    let at = |y: f32| (((y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0) as f64 * len as f64) as usize;
                    let (centre, area) = (at(p.y), at(p.y - 6.0)..at(p.y + 6.0).max(at(p.y - 6.0) + 1));
                    let found = self.diffs().nearest(centre, area).map(|i| self.diffs.runs()[i].start);
                    match found {
                        Some(o) => self.jump(o),
                        None => self.note = Some("no difference near there".into()),
                    }
                }
                Some(p) if track.contains(p) => self.dragging_scrollbar = true,
                Some(p) if near_divider(p) => self.dragging_divider = true,
                Some(p) if in_addr(p) => {
                    // The address column picks whole rows.
                    let row = ((self.scroll_px + (p.y - rect.top()) as f64) / row_h as f64).floor().max(0.0) as usize;
                    if !ctrl_click {
                        self.clear_selection();
                    } else {
                        self.commit_block();
                    }
                    self.addr_drag = Some((row, self.sel.clone()));
                }
                Some(_) if !shift && self.grab_map(hovered, alt) => {}
                Some(_) => self.selecting = true,
                None => {}
            }
        }
        // Holding a map without moving it is a click on its cell, like any other.
        let clicked = self.released_unmoved(hovered, down);
        self.selecting |= clicked;
        let pressed = pressed || clicked;
        let (first_row, y0) = self.first_row(m);

        if let Some(p) = pointer {
            if self.dragging_scrollbar {
                let span = (rect.height() - thumb_h).max(1.0);
                let t = ((p.y - rect.top() - thumb_h * 0.5) / span).clamp(0.0, 1.0);
                self.scroll_px = t as f64 * max_scroll;
            } else if self.dragging_divider {
                let columns = ((p.x - m.hex_x) / m.cell_w).round().max(1.0) as usize;
                if columns != self.columns {
                    self.set_columns(columns);
                    self.note = Some(format!("{} columns", self.columns));
                }
            } else if let Some((start, before)) = self.addr_drag.clone() {
                // Whole rows from the one pressed to the one under the pointer, as cells,
                // so later layout changes keep the same bytes.
                let row = (first_row + ((p.y - y0) / row_h).floor().max(0.0) as usize).min(self.total_rows().saturating_sub(1));
                let rows = Selection {
                    mode: selection::Mode::Rows,
                    blocks: vec![Block { a: self.row_cell(start), b: self.row_cell(row) }],
                    cells: Vec::new(),
                };
                self.sel = before;
                self.sel.add_cells(rows.ranges(&self.layout()));
                let keep_scroll = self.scroll_px;
                self.hit_offset = None;
                self.cursor = self.row_cell(row);
                self.nibble = 0;
                if pressed {
                    self.scroll_px = keep_scroll;
                } else {
                    self.ensure_cursor_visible();
                }
            } else if self.selecting {
                let row = first_row + ((p.y - y0) / row_h).floor().max(0.0) as usize;
                let col = if p.x >= m.ascii_x && m.pane != RightPane::None {
                    (((p.x - m.ascii_x) / m.char_w).floor().max(0.0) as usize / m.w).min(self.columns - 1)
                } else {
                    (((p.x - (m.hex_x - m.half_gap)) / m.cell_w).floor().max(0.0) as usize).min(self.columns - 1)
                };
                let target = self.row_start(row) + (col * m.w) as i64;
                if pressed {
                    // Shift+click extends from the existing cursor; Ctrl+press starts another
                    // block and keeps the rest; a plain press starts afresh.
                    let keep_scroll = self.scroll_px;
                    if ctrl_click && !shift {
                        self.commit_block();
                        self.move_cursor(target, true);
                        self.anchor = Some(self.cursor);
                    } else {
                        self.move_cursor(target, shift);
                    }
                    self.scroll_px = keep_scroll;
                    if !shift {
                        self.anchor = Some(self.cursor);
                    }
                } else {
                    // Dragging past the top or bottom edge scrolls, via ensure_cursor_visible.
                    self.move_cursor(target, true);
                }
            }
        }

        // After the pointer has been applied, not before: a press and its release can
        // arrive in one frame (a touch tap, a click made by a program), and that click
        // must still land on its cell.
        if !down {
            self.dragging_divider = false;
            self.addr_drag = None;
            if self.selecting && self.anchor == Some(self.cursor) {
                // A press and release on one cell is a click, not a one-cell selection.
                self.anchor = None;
                self.clicked_map = self.map_at(self.cursor).map(|l| (l.pack_id.clone(), l.map_id.clone()));
                // A second click on the same cell within half a second (Windows' own
                // double-click time) is a double-click: open its map.
                let now = ui.input(|i| i.time);
                if self.last_click.is_some_and(|(at, t)| at == self.cursor && now - t <= 0.5) {
                    self.opened_map = self.clicked_map.clone();
                    self.last_click = None;
                } else {
                    self.last_click = Some((self.cursor, now));
                }
            }
            self.dragging_scrollbar = false;
            self.selecting = false;
        }
        pointer
    }

    /// The cell under the pointer, for the original-value tooltip.
    fn hovered_cell(&self, response: &Response, pointer: Option<Pos2>, m: &Metrics) -> Option<usize> {
        let on_cells = |p: &Pos2| response.hovered() && p.x >= m.hex_x - m.half_gap && p.x < m.divider_x && p.y >= m.rect.top();
        pointer.filter(on_cells).and_then(|p| {
            let (first_row, y0) = self.first_row(m);
            let row = first_row + ((p.y - y0) / m.row_h).floor().max(0.0) as usize;
            let col = ((p.x - (m.hex_x - m.half_gap)) / m.cell_w).floor().max(0.0) as usize;
            let off = self.row_start(row) + (col.min(self.columns - 1) * m.w) as i64;
            (off >= 0 && off as usize + m.w <= self.image.len()).then_some(off as usize)
        })
    }

    /// A map edge being dragged follows the pointer, shown as the map being defined is;
    /// releasing the button over the cells puts it there.
    fn follow_edge_drag(&mut self, ui: &Ui, hovered_cell: Option<usize>, w: usize) {
        let Some(drag) = &mut self.edge_drag else { return };
        if let Some(at) = hovered_cell {
            drag.follow(at, w);
        }
        self.map_preview = Some((drag.proposed.clone(), drag.step));
        ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::ResizeHorizontal);
        let released = ui.input(|i| i.pointer.primary_released());
        if released && hovered_cell.is_some() {
            let d = self.edge_drag.take().expect("checked");
            self.map_preview = None;
            if d.proposed != d.from {
                self.request = Some(Request::MapResize { from: d.from.start, start: d.proposed.start, end: d.proposed.end });
            }
        }
    }

    /// The bars pane's scale: the type's range, or what is on screen.
    fn bar_range(&self, first_row: usize, rows_to_paint: usize, w: usize) -> (f64, f64) {
        let (mode, signed) = (self.view.mode, self.view.signed);
        if !self.bars_dynamic && !mode.is_float() {
            let (lo, hi) = mode.int_range(signed);
            return (lo as f64, hi as f64);
        }
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for r in 0..rows_to_paint {
            let start = self.row_start(first_row + r);
            for c in 0..self.columns {
                let off = start + (c * w) as i64;
                if off < 0 {
                    continue;
                }
                let Some(raw) = self.image.read(off as usize, mode) else { break };
                let v = mode.number(raw, signed);
                if v.is_finite() {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
        }
        if lo > hi {
            (0.0, 1.0)
        } else if lo == hi {
            (lo - 1.0, hi + 1.0)
        } else {
            (lo, hi)
        }
    }

    /// The visible rows: addresses, cells, the right pane and the map-name lane.
    #[allow(clippy::too_many_arguments)]
    fn paint_rows(
        &self,
        visuals: &Visuals,
        painter: &Painter,
        response: &Response,
        m: &Metrics,
        pal: &Palette,
        pointer: Option<Pos2>,
        hovered_cell: Option<usize>,
    ) {
        // Scroll may have changed above; recompute the window of rows to paint.
        let (first_row, y0) = self.first_row(m);
        let rows_to_paint = (m.rect.height() / m.row_h).ceil() as usize + 1;
        let data = self.image.data();
        let (mode, signed) = (self.view.mode, self.view.signed);
        let mut ascii = String::with_capacity(m.bpr);
        let mut text = String::with_capacity(16);
        let bar_range = (m.pane == RightPane::Bars).then(|| self.bar_range(first_row, rows_to_paint, m.w));
        if m.pane != RightPane::None {
            painter.vline(m.divider_x, m.rect.y_range(), Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color));
        }
        let cells = CellContext {
            has_selection: self.has_selection(),
            layout: self.layout(),
            active: self.active_block(),
            active_map: self.active_map(),
            // The last row painted can be wholly below the view: it must not set the scale.
            scale: self.value_scale(first_row, ((m.rect.bottom() - y0) / m.row_h).ceil().max(0.0) as usize),
            dark: visuals.dark_mode,
        };

        let mut tags = Vec::new();
        for r in 0..rows_to_paint {
            let row = first_row + r;
            let row_off = self.row_start(row);
            if row_off >= data.len() as i64 {
                break;
            }
            let y = y0 + r as f32 * m.row_h;
            // Where the row's text starts: under the map-name lane.
            let ty = y + m.lane;

            // The first row may start before the file; show the first real cell's offset.
            let shown_addr = if row_off < 0 { row_off + ((-row_off) as usize).div_ceil(m.w) as i64 * m.w as i64 } else { row_off };
            let addr_digits = m.addr_digits;
            painter.text(
                Pos2::new(m.addr_right, ty + m.text_h * 0.5),
                Align2::RIGHT_CENTER,
                if self.marks.logical { self.address_label(shown_addr) } else { format!("{shown_addr:0addr_digits$X}") },
                m.addr_font.clone(),
                pal.weak,
            );

            ascii.clear();
            for c in 0..self.columns {
                let off = row_off + (c * m.w) as i64;
                if off < 0 {
                    ascii.extend(std::iter::repeat_n(' ', m.w));
                    continue;
                }
                let off = off as usize;
                let Some(value) = self.image.read(off, mode) else { break };
                let x = m.hex_x + c as f32 * m.cell_w;
                let colour = self.paint_cell(painter, m, pal, &cells, &mut text, Pos2::new(x, y), (row, c), off, value);

                match m.pane {
                    RightPane::Ascii => {
                        for &b in &data[off..off + m.w] {
                            ascii.push(if (0x20..0x7F).contains(&b) { b as char } else { '.' });
                        }
                    }
                    RightPane::Bars => {
                        let (lo, hi) = bar_range.expect("set for bars");
                        let v = mode.number(value, signed);
                        let t = if v.is_finite() { ((v - lo) / (hi - lo)).clamp(0.0, 1.0) as f32 } else { 0.0 };
                        let x0 = m.ascii_x + (c * m.w) as f32 * m.char_w;
                        let bar_w = (m.w as f32 * m.char_w - 1.0).max(1.0);
                        let h = ((m.row_h - 3.0) * t).max(1.0);
                        let bar = Rect::from_min_size(Pos2::new(x0, y + m.row_h - 1.0 - h), Vec2::new(bar_w, h));
                        let fill = if colour == pal.changed { pal.changed } else { pal.text.gamma_multiply(0.55) };
                        painter.rect_filled(bar, 0.0, fill);
                    }
                    RightPane::None => {}
                }
            }
            if m.pane == RightPane::Ascii {
                painter.text(Pos2::new(m.ascii_x, ty + 1.0), Align2::LEFT_TOP, &ascii, m.font.clone(), pal.weak);
            }

            if m.names {
                self.row_tags(row_off, &mut tags);
                paint_tags(painter, response, m, pal, &tags, y, pointer, hovered_cell);
            }
        }
    }

    /// One cell at `at` (its text's top left, less the map-name lane): map
    /// shading, cursor, selection and search marks, map edges, a note, the map
    /// being defined, then its value. Returns the value's colour.
    #[allow(clippy::too_many_arguments)]
    fn paint_cell(
        &self,
        painter: &Painter,
        m: &Metrics,
        pal: &Palette,
        cells: &CellContext,
        text: &mut String,
        at: Pos2,
        place: (usize, usize),
        off: usize,
        value: u32,
    ) -> Color32 {
        let (x, y, w) = (at.x, at.y, m.w);
        let cell = Rect::from_min_size(Pos2::new(x - m.half_gap, y), Vec2::new(m.cell_w, m.row_h));

        // The tint by value lies under every colour that marks something. A
        // changed cell keeps only a little of it, so that its colour still reads.
        let changed = self.image.is_changed(off, w);
        let value_tint = cells.scale.and_then(|scale| self.value_tint(off, value, scale, cells.dark));
        if let Some(tint) = value_tint {
            painter.rect_filled(cell, 0.0, if changed { tint.gamma_multiply(shading::UNDER_CHANGED) } else { tint });
        }
        let covered = !self.coverage.is_empty();
        if covered {
            self.paint_covered(painter, cell, off..off + w, value_tint.is_some());
        }
        // Map shading first, so a selection over a map still shows it is one.
        let band = self.visible_band(off, cells.active_map);
        // A cell drawn in any colour of its own is never faded.
        let mut coloured = band.is_some() || value_tint.is_some();
        if let Some((_, axis, potential)) = band {
            if potential {
                painter.rect_filled(cell, 0.0, if axis { pal.potential_axis_bg } else { pal.potential_bg });
                let (y, l, r) = (cell.bottom() - 1.0, cell.left() + 1.0, cell.right() - 1.0);
                let dash = ((r - l) / 3.0).max(1.0);
                painter.hline(l..=l + dash, y, pal.potential_line);
                painter.hline(r - dash..=r, y, pal.potential_line);
            } else {
                painter.rect_filled(cell, 0.0, if axis { pal.map_axis_bg } else { pal.map_bg });
            }
        }
        if let Some(tint) = self.cell_tint.as_ref().and_then(|t| t(off, w)) {
            painter.rect_filled(cell, 0.0, tint);
            coloured = true;
        }
        if off == self.cursor {
            coloured = true;
            painter.rect_filled(cell, 2.0, pal.cursor_bg);
        } else if self.is_selected(cells, off) {
            painter.rect_filled(cell, 0.0, pal.sel_bg);
            coloured = true;
        } else if self.echo_at(off) {
            painter.rect_filled(cell, 0.0, pal.echo_bg);
            coloured = true;
        } else if !self.hits.is_empty() && self.hit_covering(off, w).is_some() {
            painter.rect_filled(cell, 0.0, pal.hit_bg);
            coloured = true;
        }
        // The fills above are washes or pale, and can come close to the tint of
        // the cells beside them. The outline tells what is selected on any of them.
        // Every line stays in the gap beside the digits, which narrows with the
        // zoom. The cursor's box takes the place of the outline on its cell.
        let line = OUTLINE.min(m.half_gap);
        let mut lifted = 0.0;
        if off == self.cursor {
            if self.editing {
                painter.rect_stroke(cell, 2.0, Stroke::new(line.min(1.5), pal.edit), StrokeKind::Inside);
            } else {
                Sides::ALL.paint(painter, cell, line, pal.cursor_line);
            }
            lifted = line;
        } else if self.is_selected(cells, off) {
            let sides = self.edges(place, |o| self.is_selected(cells, o));
            sides.paint(painter, cell, line, pal.outline);
            lifted = if sides.bottom { line } else { 0.0 };
        } else if self.echo_at(off) {
            self.edges(place, |o| self.echo_at(o)).paint(painter, cell, line.min(1.0), pal.outline);
        }
        // Start and end bars distinguish adjacent maps even when
        // both have the same fill or a selection covers them.
        if let Some((range, axis, potential)) = band {
            let colour = if axis {
                self.colours.map_axis
            } else if potential {
                self.colours.potential
            } else {
                self.colours.map
            };
            let edge = Stroke::new(1.5, colour.lerp_to_gamma(pal.text, 0.25));
            if off - range.start < w {
                painter.vline(cell.left() + 0.75, cell.y_range(), edge);
            }
            if range.end - off <= w {
                painter.vline(cell.right() - 0.75, cell.y_range(), edge);
            }
        }
        if covered && self.paint_storage(painter, cell, off..off + w) {
            coloured = true;
        }
        self.paint_note_cell(painter, cell, off);
        self.paint_bookmark_cell(painter, cell, off);

        // The map being defined, over everything: its cells, and a bar where each of its rows starts.
        if let Some((pr, line)) = &self.map_preview
            && pr.contains(&off)
        {
            painter.rect_filled(cell, 0.0, pal.map_preview.gamma_multiply(0.30));
            coloured = true;
            if *line > 0 && (off - pr.start).is_multiple_of(*line) {
                painter.rect_filled(Rect::from_min_size(cell.min, Vec2::new(3.0, m.row_h)), 0.0, pal.map_preview);
            }
        }
        let mut colour = if changed {
            pal.changed
        } else if value_tint.is_none() && (value == 0 || (w == 1 && value == 0xFF)) {
            // Pale text would be hard to read on a tint, which tells these cells apart anyway.
            pal.weak
        } else {
            pal.text
        };
        // Only plain text: a cell of 00 or FF is pale already.
        if colour == pal.text && !coloured && self.fades(off) && self.note_at(off).is_none() {
            colour = shading::faded(colour, pal.panel_fill);
        }
        if colour == pal.changed {
            // Not colour alone (HEX-9): a mark under the cell too, over any line there.
            let mark = Rect::from_min_size(Pos2::new(x, y + m.row_h - lifted.max(0.5) - 1.5), Vec2::new(m.digits as f32 * m.char_w, 1.5));
            painter.rect_filled(mark, 0.0, pal.changed);
        }
        let ty = y + m.lane;
        if m.plain {
            painter.text(Pos2::new(x, ty + 1.0), Align2::LEFT_TOP, &self.hex8[value as usize], m.font.clone(), colour);
        } else {
            let original = self.image.read_baseline(off, self.view.mode).unwrap_or(value);
            self.view.format_cell(value, original, text);
            if text.chars().count() > m.digits {
                // Too wide for the column: say so rather than overlap the next cell.
                text.clear();
                text.extend(std::iter::repeat_n('#', m.digits));
            }
            // Right-aligned, so decimals and signs line up down a column.
            let right = Pos2::new(x + m.digits as f32 * m.char_w, ty + 1.0);
            painter.text(right, Align2::RIGHT_TOP, &*text, m.font.clone(), colour);
        }
        colour
    }

    fn is_selected(&self, cells: &CellContext, off: usize) -> bool {
        cells.has_selection
            && (cells.active.is_some_and(|b| b.contains(self.sel.mode, &cells.layout, off)) || self.sel.contains(&cells.layout, off))
    }

    /// The sides of the cell at `place` (row and column on screen) whose
    /// neighbour is not `chosen`. Rows can be hidden, so the ones above and
    /// below are those drawn there, not the bytes a row before and after.
    fn edges(&self, (row, column): (usize, usize), chosen: impl Fn(usize) -> bool) -> Sides {
        let w = self.view.mode.width() as i64;
        let at = |row: Option<usize>, column: Option<usize>| {
            let (Some(row), Some(column)) = (row, column.filter(|c| *c < self.columns)) else { return false };
            let off = self.row_start(row) + column as i64 * w;
            // A cell the file ends in is not drawn.
            off >= 0 && off + w <= self.image.len() as i64 && chosen(off as usize)
        };
        Sides {
            top: !at(row.checked_sub(1), Some(column)),
            right: !at(Some(row), Some(column + 1)),
            bottom: !at(Some(row + 1), Some(column)),
            left: !at(Some(row), column.checked_sub(1)),
        }
    }

    /// The overview bar: classes, difference ticks and the thumb.
    fn paint_overview(&mut self, visuals: &Visuals, painter: &Painter, m: &Metrics, pal: &Palette, max_scroll: f64, thumb_h: f32) {
        let (rect, track) = (m.rect, m.track);
        let thumb_fill = visuals.widgets.inactive.bg_fill;
        let thumb_line = visuals.widgets.hovered.fg_stroke.color;
        painter.rect_filled(track, 0.0, visuals.extreme_bg_color);
        let rows = track.height().max(0.0) as usize;
        let extra = self.extra_ticks.as_ref().map(|x| (x.diffs.ticks(self.image.len(), rows), x.colour));
        let colours = self.colours;
        let (classes, ticks, hit_ticks) = self.track_rows(rows);
        let class_col = |c: Class| class_colour(c, &colours);
        // Runs of one colour are painted as one rectangle.
        let paint_runs = |x0: f32, x1: f32, colour_at: &dyn Fn(usize) -> Option<Color32>| {
            let mut start = 0;
            while start < rows {
                let c = colour_at(start);
                let mut end = start + 1;
                while end < rows && colour_at(end) == c {
                    end += 1;
                }
                if let Some(c) = c {
                    let r = Rect::from_min_max(Pos2::new(x0, track.top() + start as f32), Pos2::new(x1, track.top() + end as f32));
                    painter.rect_filled(r, 0.0, c);
                }
                start = end;
            }
        };
        paint_runs(track.left() + 5.0, track.right(), &|r| classes[r].and_then(class_col));
        paint_runs(track.left(), track.left() + 4.0, &|r| ticks[r].then_some(pal.changed));
        paint_runs(track.right() - 4.0, track.right(), &|r| hit_ticks[r].then_some(pal.hit));
        if let Some((extra, colour)) = &extra {
            paint_runs(track.left() + 5.0, track.left() + 9.0, &|r| extra[r].then_some(*colour));
        }
        self.paint_mark_ticks(painter, track, rows);
        self.paint_coverage_strip(painter, track);
        self.paint_bookmark_ticks(painter, track);
        let t = if max_scroll > 0.0 { (self.scroll_px / max_scroll) as f32 } else { 0.0 };
        let thumb = Rect::from_min_size(
            Pos2::new(track.left() + 5.0, rect.top() + (rect.height() - thumb_h) * t),
            Vec2::new(SCROLLBAR_W - 6.0, thumb_h),
        );
        // See-through, so the colours under it still show.
        painter.rect_filled(thumb, 3.0, thumb_fill.gamma_multiply(0.55));
        painter.rect_stroke(thumb, 3.0, Stroke::new(1.0, thumb_line), StrokeKind::Inside);
    }

    /// The original value of a changed cell under the pointer (HEX-9).
    fn changed_tooltip(&self, response: &Response, hovered_cell: Option<usize>, w: usize) {
        let Some(off) = hovered_cell.filter(|&o| self.image.is_changed(o, w)) else { return };
        let mode = self.view.mode;
        let (now, was) = (self.image.read(off, mode).unwrap_or(0), self.image.read_baseline(off, mode).unwrap_or(0));
        let unit = self.view.unit.clone();
        let (now_s, was_s) = (self.view.format_value(now), self.view.format_value(was));
        let delta = self.view.value(now) - self.view.value(was);
        let digits = self.view.digits();
        let hd = mode.hex_digits();
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.label(format!("{off:08X}  changed"));
            ui.monospace(format!("{} {was_s} {unit}  ({was:0hd$X}h)", self.image.baseline_label().to_ascii_lowercase()));
            ui.monospace(format!("now      {now_s} {unit}  ({now:0hd$X}h)"));
            if delta.is_finite() {
                ui.monospace(format!("change   {delta:+.digits$}"));
            }
        });
    }

    /// A note's corner flag on its first cell and a line over each cell it covers.
    fn paint_note_cell(&self, painter: &eframe::egui::Painter, cell: Rect, off: usize) {
        if self.marks.notes.is_empty() {
            return;
        }
        let Some(n) = self.note_at(off) else { return };
        let colour = if n.marker { MARKER_COLOUR } else { NOTE_COLOUR };
        painter.rect_filled(Rect::from_min_size(cell.min, Vec2::new(cell.width(), 1.5)), 0.0, colour);
        if n.range.start == off || (off > n.range.start && off - n.range.start < self.view.mode.width()) {
            let s = (cell.height() * 0.4).max(4.0);
            painter.add(eframe::egui::Shape::convex_polygon(
                vec![cell.min, cell.min + Vec2::new(s, 0.0), cell.min + Vec2::new(0.0, s)],
                colour,
                Stroke::NONE,
            ));
        }
    }

    /// The hovered cell's note, as a tooltip (a changed cell shows its original instead).
    fn note_tooltip(&self, response: &eframe::egui::Response, hovered: Option<usize>) {
        let Some(off) = hovered.filter(|&o| !self.image.is_changed(o, self.view.mode.width())) else { return };
        let Some(n) = self.note_at(off) else { return };
        let (kind, title, range) = (if n.marker { "marker" } else { "note" }, n.title.clone(), n.range.clone());
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.label(format!("{kind} {:08X}–{:08X}", range.start, range.end - 1));
            ui.label(title);
            ui.weak("Ctrl+Shift+N edits it");
        });
    }

    /// Ticks on the overview bar: map extents just inside its left edge, notes
    /// just inside its right.
    fn paint_mark_ticks(&mut self, painter: &eframe::egui::Painter, track: Rect, rows: usize) {
        let len = self.image.len();
        if rows == 0 || len == 0 || (self.map_labels.is_empty() && self.marks.notes.is_empty()) {
            return;
        }
        let maps_key =
            self.map_labels.iter().fold(self.map_labels.len(), |h, l| h.wrapping_mul(31).wrapping_add(l.range.start ^ (l.range.end << 7)));
        let key = (rows, maps_key, self.marks.notes_rev);
        if self.marks.ticks.as_ref().is_none_or(|(k, _, _)| *k != key) {
            let mark = |ranges: &mut dyn Iterator<Item = std::ops::Range<usize>>| {
                let mut t = vec![false; rows];
                for r in ranges {
                    let (a, b) = (r.start * rows / len, (r.end.saturating_sub(1)) * rows / len);
                    for row in t.iter_mut().take(b.min(rows - 1) + 1).skip(a.min(rows - 1)) {
                        *row = true;
                    }
                }
                t
            };
            let maps = mark(&mut self.map_labels.iter().map(|l| l.range.clone()));
            let notes = mark(&mut self.marks.notes.iter().map(|n| n.range.clone()));
            self.marks.ticks = Some((key, maps, notes));
        }
        let (_, maps, notes) = self.marks.ticks.as_ref().expect("just set");
        let map_col = self.colours.map;
        for (ticks, x0, x1, colour) in
            [(maps, track.left() + 5.0, track.left() + 8.0, map_col), (notes, track.right() - 8.0, track.right() - 5.0, NOTE_COLOUR)]
        {
            let mut r = 0;
            while r < rows {
                if !ticks[r] {
                    r += 1;
                    continue;
                }
                let start = r;
                while r < rows && ticks[r] {
                    r += 1;
                }
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(x0, track.top() + start as f32), Pos2::new(x1, track.top() + r.max(start + 2) as f32)),
                    0.0,
                    colour,
                );
            }
        }
    }
}

/// Fonts, sizes and column positions of one frame of the hex view.
struct Metrics {
    rect: Rect,
    /// The overview bar, which is also the scrollbar.
    track: Rect,
    font: FontId,
    addr_font: FontId,
    tag_font: FontId,
    char_w: f32,
    text_h: f32,
    /// Height of the map-name lane above each row's values (0 without names).
    lane: f32,
    row_h: f32,
    names: bool,
    /// Bytes per cell.
    w: usize,
    /// Characters per cell.
    digits: usize,
    plain: bool,
    bpr: usize,
    cell_w: f32,
    half_gap: f32,
    addr_digits: usize,
    addr_right: f32,
    gap: f32,
    hex_x: f32,
    divider_x: f32,
    ascii_x: f32,
    pane: RightPane,
}

/// The colours of one frame, mixed for the light or dark theme.
struct Palette {
    text: Color32,
    weak: Color32,
    panel_fill: Color32,
    sel_bg: Color32,
    echo_bg: Color32,
    cursor_bg: Color32,
    /// Round the outer edge of the selection, and round the cursor.
    outline: Color32,
    cursor_line: Color32,
    changed: Color32,
    edit: Color32,
    hit: Color32,
    hit_bg: Color32,
    map_bg: Color32,
    map_axis_bg: Color32,
    potential_bg: Color32,
    potential_axis_bg: Color32,
    potential_line: Stroke,
    map_preview: Color32,
}

impl Palette {
    /// `compared` when cells are coloured by a comparison. Its strong blue is
    /// close to the light theme's accent, so the lines are darker there.
    fn new(visuals: &Visuals, colours: crate::theme::Colours, compared: bool) -> Palette {
        let accent = crate::theme::pal().accent;
        let outline = if compared && !visuals.dark_mode { accent.lerp_to_gamma(visuals.text_color(), 0.5) } else { accent };
        let mix = |c: Color32, dark: f32, light: f32| c.gamma_multiply(if visuals.dark_mode { dark } else { light });
        Palette {
            text: visuals.text_color(),
            weak: visuals.weak_text_color(),
            panel_fill: visuals.panel_fill,
            sel_bg: mix(colours.selection, 0.55, 0.6),
            echo_bg: mix(colours.selection, 0.22, 0.25),
            cursor_bg: colours.cursor,
            outline,
            // The high contrast theme edits in the outline's yellow: the cursor must not
            // look like that, nor have the colour of the digits beside it.
            cursor_line: if distance(outline, colours.edit) < 60.0 { crate::theme::pal().select } else { outline },
            changed: colours.changed,
            edit: colours.edit,
            hit: colours.hit,
            hit_bg: mix(colours.hit, 0.30, 0.45),
            map_bg: mix(colours.map, 0.22, 0.30),
            map_axis_bg: mix(colours.map_axis, 0.22, 0.30),
            // Potential maps: their own colour, axes lighter, and a dashed underline
            // so they do not rest on colour alone.
            potential_bg: mix(colours.potential, 0.30, 0.38),
            potential_axis_bg: mix(colours.map_axis, 0.16, 0.20),
            potential_line: Stroke::new(1.0, colours.potential),
            map_preview: colours.map_preview,
        }
    }
}

/// What every cell of a frame is painted against.
struct CellContext<'a> {
    has_selection: bool,
    layout: Layout,
    active: Option<Block>,
    active_map: Option<&'a MapLabel>,
    /// The value shading's smallest and largest value on screen, when it is on.
    scale: Option<(f64, f64)>,
    dark: bool,
}

/// The map-name lane of one row at `y`. Each tag has the space up to the next
/// start, never the ASCII pane or scrollbar. Hover reveals a shortened name in full.
#[allow(clippy::too_many_arguments)]
fn paint_tags(
    painter: &Painter,
    response: &Response,
    m: &Metrics,
    pal: &Palette,
    tags: &[RowTag],
    y: f32,
    pointer: Option<Pos2>,
    hovered_cell: Option<usize>,
) {
    let left = |col: usize| m.hex_x - m.half_gap + col as f32 * m.cell_w;
    for (i, tag) in tags.iter().enumerate() {
        let x = left(tag.column);
        let next = tags.get(i + 1).map_or(m.divider_x, |other| left(other.column));
        let room = next.min(m.track.left()) - x - 1.0;
        if room < 6.0 {
            continue;
        }
        let mut job = eframe::egui::text::LayoutJob::simple_singleline(tag.text.to_owned(), m.tag_font.clone(), pal.text);
        job.wrap.max_width = room - 6.0;
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = painter.layout_job(job);
        let size = Vec2::new((galley.size().x + 6.0).min(room), m.lane);
        let tag_rect = Rect::from_min_size(Pos2::new(x, y), size);
        let on_tag = response.hovered() && pointer.is_some_and(|p| tag_rect.contains(p));
        let hot = on_tag || hovered_cell.is_some_and(|off| tag.range.contains(&off));
        let fill = pal.panel_fill.lerp_to_gamma(tag.accent, if hot { 0.48 } else { 0.24 });
        painter.rect_filled(tag_rect, 2.0, fill);
        let pos = Pos2::new(x + 3.0, y + (m.lane - galley.size().y) * 0.5);
        if on_tag && galley.elided {
            response.clone().on_hover_text_at_pointer(tag.text);
        }
        painter.with_clip_rect(tag_rect).galley(pos, galley, pal.text);
    }
}

/// The overview bar's colour for a class (none for empty fill).
pub fn class_colour(c: Class, colours: &crate::theme::Colours) -> Option<Color32> {
    match c {
        Class::Empty => None,
        Class::Data => Some(colours.data),
        Class::Code => Some(colours.code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;

    fn grid_with_axes() -> HexGrid {
        let mut grid = HexGrid::new(Image::new(vec![0xAB; 256]));
        grid.map_labels.push(MapLabel {
            layout: None,
            axes: vec![(0..2, "X"), (5..7, "Y")],
            range: 2..5,
            text: "Long map name followed by a second axis".into(),
            map_id: "m".into(),
            pack_id: "p".into(),
            step: 1,
            potential: true,
        });
        grid.cursor = 3;
        grid.map_bands = vec![(0..2, true), (2..5, false), (5..7, true)];
        grid.potential_bands = vec![0..7];
        grid
    }

    #[test]
    fn axis_labels_and_fills_follow_only_the_active_map() {
        let mut grid = grid_with_axes();
        assert_eq!(grid.map_band_at(0), Some(true));
        assert_eq!(grid.map_band_at(6), Some(true));
        grid.cursor = 10;
        assert_eq!(grid.map_band_at(0), None);
        assert_eq!(grid.map_band_at(6), None);
        assert_eq!(grid.map_band_at(3), Some(false));
        let mut tags = Vec::new();
        grid.row_tags(0, &mut tags);
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].text, grid.map_labels[0].text);
    }

    #[test]
    fn compact_gutter_preserves_wide_logical_addresses() {
        let mut grid = grid_with_axes();
        assert_eq!(grid.address_digits(), 6);
        grid.marks.logical = true;
        assert_eq!(grid.address_digits(), 8);
        grid.marks.addresses = AddressMap::new(
            vec![le_core::address::Span { kind: le_core::project::RegionKind::Flash, start: 0xFFFF_FFF0, length: 256, offset: Some(0) }],
            256,
        );
        assert_eq!(grid.address_digits(), 9);
        assert_eq!(grid.address_label(16), "100000000");
    }

    #[test]
    fn shared_starts_and_first_row_padding_do_not_stack_labels() {
        let mut grid = grid_with_axes();
        grid.map_labels[0].axes.insert(1, (2..5, "Y"));
        let mut tags = Vec::new();
        grid.row_tags(-2, &mut tags);
        assert_eq!(
            tags.iter().map(|tag| (tag.column, tag.text)).collect::<Vec<_>>(),
            vec![(2, "X"), (4, grid.map_labels[0].text.as_str()), (7, "Y")]
        );
        grid.row_tags(16, &mut tags);
        assert!(tags.is_empty());
    }

    #[test]
    fn hex_labels_stop_before_the_next_axis_and_stay_above_values() {
        let mut h = Harness::builder().with_size([800.0, 400.0]).build_ui_state(|ui, grid: &mut HexGrid| grid.show(ui), grid_with_axes());
        h.run();
        let bounds = |name: &str| {
            h.output()
                .shapes
                .iter()
                .find_map(|paint| match &paint.shape {
                    eframe::egui::Shape::Text(t) if t.galley.text() == name => Some(t.visual_bounding_rect().intersect(paint.clip_rect)),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {name}"))
        };
        let x = bounds("X");
        let map = bounds(&h.state().map_labels[0].text);
        let y = bounds("Y");
        let value = bounds("AB");
        assert!(x.right() <= map.left() && map.right() <= y.left());
        assert!(map.bottom() <= value.top() + 1.0);
        assert!(bounds("000000").right() < value.left());
    }
}
