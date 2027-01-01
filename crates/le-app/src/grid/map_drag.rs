//! Moving or duplicating a whole map with the mouse. A press with `Alt` held
//! on a map whose cells are all selected takes hold of it; "Drag map" in the
//! right-click menu does so for any map. Without `Alt` a press selects cells,
//! as it always has, so that a slip of the mouse never moves a definition.
//! Only the definition moves, never the bytes.
use super::*;
use eframe::egui::CursorIcon;

/// Where a dragged map was dropped, for the map list to carry out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapMove {
    pub pack_id: String,
    pub map_id: String,
    /// Bytes from where the map was; its axes in the file go the same way.
    pub by: i64,
    /// Leave the map and put a copy there (`Ctrl`).
    pub copy: bool,
}

/// A map following the mouse.
#[derive(Clone, Debug, PartialEq)]
pub struct MapDrag {
    map: MapLabel,
    /// The cell it was taken hold of by.
    grabbed: usize,
    /// Chosen in the menu: it follows until a click, not until the release.
    by_menu: bool,
    /// The mouse has left the grabbed cell since the press.
    moved: bool,
    /// How far it would move if dropped now.
    by: i64,
    /// Every byte of the map and its axes would lie in the file.
    fits: bool,
}

impl MapDrag {
    fn new(map: MapLabel, grabbed: usize, by_menu: bool) -> Self {
        MapDrag { map, grabbed, by_menu, moved: false, by: 0, fits: true }
    }

    /// Where its values would start and end, if they fit the file.
    pub fn proposed(&self) -> Option<std::ops::Range<usize>> {
        let at = |v: usize| v.checked_add_signed(self.by as isize);
        self.fits.then(|| Some(at(self.map.range.start)?..at(self.map.range.end)?)).flatten()
    }
}

impl HexGrid {
    /// The map the user can take hold of at this cell: one whose cells are
    /// exactly the selection. Several maps can lie on the same cells, such as
    /// a copy not yet moved or the flags of one byte: then it is the one picked in the list.
    fn selected_map_at(&self, at: usize) -> Option<&MapLabel> {
        if !self.can_edit_maps || !self.sel.blocks.is_empty() || self.active_block().is_some() || self.marks.paste.is_some() {
            return None;
        }
        let selected = |l: &&MapLabel| {
            l.contains(at)
                && !self.source_packs.contains(&l.pack_id)
                && match &l.layout {
                    Some(layout) => layout.ranges() == self.sel.cells,
                    None => self.sel.cells.as_slice() == std::slice::from_ref(&l.range),
                }
        };
        let picked = |l: &&MapLabel| self.picked_map.as_ref().is_some_and(|(pack, map)| *pack == l.pack_id && *map == l.map_id);
        self.map_labels.iter().filter(selected).find(picked).or_else(|| self.map_labels.iter().find(selected))
    }

    /// Take hold of the selected map at a cell pressed with `Alt` held. False when there is none.
    pub(super) fn grab_map(&mut self, at: Option<usize>, alt: bool) -> bool {
        self.map_drag = at.filter(|_| alt).and_then(|at| Some(MapDrag::new(self.selected_map_at(at)?.clone(), at, false)));
        self.map_drag.is_some()
    }

    /// Start moving the map at `at` from the menu.
    pub(super) fn drag_map_from_menu(&mut self, at: usize) {
        let Some(map) = self.map_at(at).cloned() else { return };
        self.note =
            Some(format!("Drag {}: move the mouse to its new place and click. Ctrl-click duplicates it, Esc leaves it", map.name()));
        self.map_drag = Some(MapDrag::new(map, at, true));
    }

    /// A press on a selected map released on the same cell is a plain click.
    pub(super) fn released_unmoved(&mut self, hovered: Option<usize>, down: bool) -> bool {
        let click = !down && self.map_drag.as_ref().is_some_and(|d| !d.by_menu && !d.moved && hovered == Some(d.grabbed));
        if click {
            self.map_drag = None;
        }
        click
    }

    /// The dragged map follows the pointer in whole cells of the view, shown as
    /// a map being defined is; releasing the button over the cells drops it.
    pub(super) fn follow_map_drag(&mut self, ui: &Ui, hovered: Option<usize>) {
        let len = self.image.len() as i64;
        let Some(mut drag) = self.map_drag.take() else {
            // Show that the map can be taken hold of before it is.
            if ui.input(|i| i.modifiers.alt) && hovered.is_some_and(|at| self.selected_map_at(at).is_some()) {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
            return;
        };
        let (released, down, copy) =
            ui.input(|i| (i.pointer.primary_released(), i.pointer.primary_down(), i.modifiers.ctrl || i.modifiers.command));
        if let Some(at) = hovered {
            drag.moved |= at != drag.grabbed;
            let start = drag.map.range.start as i64;
            let wanted = start + at as i64 - drag.grabbed as i64;
            drag.by = match usize::try_from(wanted) {
                // Off the grid of cells (another column origin) it snaps back on.
                Ok(wanted) if at != drag.grabbed => self.align(wanted) as i64 - start,
                _ => wanted - start,
            };
            let mut bytes = drag.map.axes.iter().map(|(r, _)| r).chain([&drag.map.range]);
            drag.fits = bytes.all(|r| r.start as i64 + drag.by >= 0 && r.end as i64 + drag.by <= len);
        }
        if (released && (hovered.is_some() || !drag.by_menu)) || (!drag.by_menu && !down) {
            self.map_preview = None;
            let name = drag.map.name();
            self.note = match drag.proposed() {
                None => Some(format!("{name} was left as it was: it or an axis would run off the file")),
                Some(_) if hovered.is_none() || !released || drag.by == 0 => Some(format!("{name} was left as it was")),
                // The map list carries it out, and says what was done once it is.
                Some(_) => {
                    let (pack_id, map_id) = (drag.map.pack_id, drag.map.map_id);
                    self.moved_map = Some(MapMove { pack_id, map_id, by: drag.by, copy });
                    None
                }
            };
            return;
        }
        if drag.moved || drag.by_menu {
            let to = drag.proposed();
            ui.ctx().set_cursor_icon(match (&to, copy) {
                (None, _) => CursorIcon::NotAllowed,
                (_, true) => CursorIcon::Copy,
                _ => CursorIcon::Grabbing,
            });
            if drag.by != 0 {
                self.note = Some(match &to {
                    Some(to) => format!("{} {} to {:X}", if copy { "duplicate" } else { "move" }, drag.map.name(), to.start),
                    None => format!("{} or an axis of it would run off the file", drag.map.name()),
                });
            }
            self.map_preview = to.map(|to| (to, drag.map.step));
        }
        self.map_drag = Some(drag);
    }

    /// Leave a map being dragged where it was (`Esc`).
    pub(super) fn cancel_map_drag(&mut self) -> bool {
        let dragging = self.map_drag.take().is_some();
        if dragging {
            self.map_preview = None;
        }
        dragging
    }
}
