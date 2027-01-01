//! One transient map follows genuine value bytes. Already open windows belong
//! to the user and a draft must stay with the map in which it was started.
use super::*;

#[derive(Default)]
pub(super) struct Follow {
    enabled: bool,
    pub(super) serial: Option<u64>,
    last: Option<(usize, u64, usize)>,
    message: &'static str,
}

impl MapWindow {
    fn has_draft(&self) -> bool {
        !self.entry.trim().is_empty()
            || self.focus_entry
            || self.dragging.is_some()
            || self.axis_edit.is_some()
            || self.pending.is_some()
            || self.confirm.is_some()
            || self.fill.is_some()
            || self.paste_review.is_some()
            || self.resample.is_some()
            || self.requests.is_pending(|r| *r == WindowRequest::Properties)
    }
}

fn display_cell(map: &MapDef, at: usize) -> (usize, usize) {
    let offset = at - map.address as usize;
    let (line, along) = (offset / map.line_step(), (offset % map.line_step()) / map.cell_step());
    let (mut r, c) = if map.column_major { (along, line) } else { (line, along) };
    if map.rows_reversed {
        r = map.stored_size().0 - 1 - r;
    }
    let (mut row, mut col) = if map.transpose { (c, r) } else { (r, c) };
    if map.mirror_y {
        row = map.rows as usize - 1 - row;
    }
    if map.mirror_x {
        col = map.columns as usize - 1 - col;
    }
    (row, col)
}

impl MapsUi {
    pub(crate) fn follow_menu(&mut self, ui: &mut egui::Ui) {
        if ui.checkbox(&mut self.follow.enabled, "Follow cursor in editable map").changed() {
            self.follow.last = None;
            if !self.follow.enabled {
                self.follow.serial = None;
            }
        }
        if self.follow.enabled {
            if let Some(id) = self.follow.serial
                && let Some(w) = self.windows.iter().find(|w| w.serial == id)
            {
                if ui.button("Pin this map").on_hover_text(&w.map_id).clicked() {
                    self.follow = Follow::default();
                    ui.close();
                }
            } else {
                ui.weak(self.follow.message);
            }
        }
    }

    pub(crate) fn following(&self) -> bool {
        self.follow.enabled
    }

    fn pin_followed(&mut self, grid: &mut HexGrid) {
        self.follow = Follow::default();
        grid.note = Some("Map pinned to keep your edit with its original definition.".into());
    }

    pub(super) fn follow_cursor(&mut self, p: &Project, g: &mut HexGrid) {
        if !self.follow.enabled {
            return;
        }
        let pos = self.follow.serial.and_then(|id| self.windows.iter().position(|w| w.serial == id && w.open));
        if self.follow.serial.is_some() && pos.is_none() {
            self.follow = Follow::default();
            return;
        }
        let key = (g.cursor, p.pack_generation(), p.active_index());
        if self.follow.last == Some(key) {
            return;
        }
        if let Some(i) = pos
            && self.windows[i].has_draft()
        {
            self.pin_followed(g);
            return;
        }
        self.follow.last = Some(key);
        let element = &p.active_element().element_id;
        let mut matches = p
            .pack_list()
            .filter(|(_, enabled)| *enabled)
            .flat_map(|(pack, _)| pack.maps.iter().map(move |m| (&pack.pack_id, m)))
            .filter(|(_, m)| !m.potential && m.element_id == *element && m.contains_cell_byte(g.cursor));
        let target = matches.next();
        let target = if matches.next().is_some() {
            self.follow.message = "Several maps overlap here. Open the intended map from the list.";
            None
        } else if let Some((pack, m)) = target
            && self.windows.iter().any(|w| w.open && Some(w.serial) != self.follow.serial && &w.pack_id == pack && w.map_id == m.map_id)
        {
            self.follow.message = "That map already has a pinned window.";
            None
        } else {
            self.follow.message = "Move onto a defined map value.";
            target
        };
        let Some((pack, map)) = target else {
            if let Some(i) = pos {
                self.windows.remove(i);
            }
            self.follow.serial = None;
            return;
        };
        let i = if let Some(i) = pos {
            let w = &mut self.windows[i];
            if w.map_id != map.map_id || &w.pack_id != pack {
                w.pack_id = pack.clone();
                self.serial += 1;
                w.move_to(&map.map_id, self.serial, &self.cameras);
                w.raise = false;
            }
            i
        } else {
            let focus = self.focus.take();
            self.open_window(pack, &map.map_id);
            self.focus = focus;
            self.windows.len() - 1
        };
        let w = &mut self.windows[i];
        self.follow.serial = Some(w.serial);
        w.cursor = display_cell(map, g.cursor);
        w.anchor = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::DataMode;
    #[test]
    fn editable_follow_clears_on_gaps_and_pins_typed_edits() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::create(&dir.path().join("follow.ltproj"), "Follow", vec![0; 64]).unwrap();
        let id = &p.active_element().element_id;
        let mut a = MapDef::new("A", id, 2, 3, 1, DataMode::U8);
        a.cell_stride = 1;
        let b = MapDef::new("B", id, 20, 3, 1, DataMode::U8);
        let mut pack = Pack::new("User", Origin::User);
        pack.maps = vec![a.clone(), b.clone()];
        p.save_pack(pack).unwrap();
        let mut g = crate::app::session::project_grid(&p, 1.);
        let mut s = MapsUi::new();
        s.follow.enabled = true;
        for (offset, m) in [(4, &a), (21, &b)] {
            g.jump(offset);
            s.follow_cursor(&p, &mut g);
            assert_eq!(s.windows.len(), 1);
            assert_eq!(s.windows[0].map_id, m.map_id);
            assert_eq!(s.windows[0].cursor, (0, 1));
        }
        g.jump(3);
        s.follow_cursor(&p, &mut g);
        assert!(s.windows.is_empty());
        g.jump(2);
        s.follow_cursor(&p, &mut g);
        s.windows[0].entry = "42".into();
        g.jump(21);
        s.follow_cursor(&p, &mut g);
        assert!(!s.following());
        assert_eq!(s.windows[0].entry, "42");
        assert_eq!(s.windows[0].map_id, a.map_id);
    }
}
