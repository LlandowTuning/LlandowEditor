//! "Confirm and next" and "Dismiss and next" in a potential map's window: the
//! shown map is checked and the window goes on to the pack's next potential
//! map, in the order the window's arrows and Page Down step through the pack.
//!
//! The check itself is the list's own Confirm or Dismiss, so it is the same
//! undo step. After the last potential map the window stays and says so (a
//! dismissed map's window closes, so then the main status line says it).
//!
//! A detector's own pack is read-only: there a potential map is hidden, not
//! dismissed, and confirming it is a copy into a personal set with its own
//! dialog. Its window has "Hide and next" beside "Hide map".

use super::*;

/// The next potential map after the one at `at`, in the pack's order and in the same memory.
pub(super) fn next_potential(maps: &[MapDef], at: usize) -> Option<&MapDef> {
    let here = maps.get(at)?;
    maps[at + 1..].iter().find(|m| m.potential && m.element_id == here.element_id)
}

/// What to say after the last one: `earlier` potential maps of the pack come before it, unchecked.
fn last_one(earlier: usize) -> String {
    let last = "That was the last potential map in this pack";
    match earlier {
        0 => format!("{last}."),
        1 => format!("{last}. 1 before it is still to check."),
        n => format!("{last}. {n} before it are still to check."),
    }
}

/// The button beside Confirm (`confirm`), Dismiss, or a read-only pack's Hide map (`source`).
pub(super) fn button(ui: &mut Ui, win: &mut MapWindow, confirm: bool, source: bool) -> bool {
    let (text, tip) = match (confirm, source) {
        (true, _) => ("Confirm and next", "This is a map: mark it checked, and show the pack's next potential map"),
        (false, false) => ("Dismiss and next", "Not a map: take it out, and show the pack's next potential map"),
        (false, true) => ("Hide and next", "Hide this map, and show the pack's next potential map"),
    };
    let clicked = ui.button(text).on_hover_text(tip).clicked();
    if clicked {
        win.requests.request(WindowRequest::CheckNext { confirm });
    }
    clicked
}

impl MapsUi {
    /// Carry out a window's "Confirm and next" or "Dismiss and next": queue the
    /// check as the list's action and show the next potential map in its place.
    pub(super) fn check_and_next(&mut self, project: &Project, grid: &mut HexGrid) {
        let asked = self.windows.iter_mut().enumerate().find_map(|(at, w)| {
            let request = w.requests.take_if(|r| matches!(r, WindowRequest::CheckNext { .. }))?;
            Some((at, matches!(request, WindowRequest::CheckNext { confirm: true })))
        });
        let Some((at, confirm)) = asked else { return };
        let (pack_id, map_id) = (self.windows[at].pack_id.clone(), self.windows[at].map_id.clone());
        // Confirming in a read-only pack is a copy with its own dialog: not something to pass by on the way to the next map.
        let Some(pack) = project.pack(&pack_id).filter(|p| project.is_writable() && !(confirm && p.is_source())) else { return };
        let Some(place) = pack.maps.iter().position(|m| m.map_id == map_id && m.potential) else { return };
        let ids = vec![map_id];
        self.pending.push(if confirm { ListAction::Confirm(pack_id.clone(), ids) } else { ListAction::Dismiss(pack_id.clone(), ids) });
        let here = &pack.maps[place];
        let Some(next) = next_potential(&pack.maps, place) else {
            let earlier = pack.maps[..place].iter().filter(|m| m.potential && m.element_id == here.element_id).count();
            if confirm {
                self.windows[at].note = Some(format!("Confirmed. {}", last_one(earlier)));
            } else {
                // Its window closes with the map.
                let done = if pack.is_source() { "hidden" } else { "dismissed" };
                grid.note = Some(format!("{} {done}. {}", here.name, last_one(earlier)));
            }
            return;
        };
        let next_id = next.map_id.clone();
        // A window that follows the cursor stays with the map it was moved to by hand.
        if self.follow.serial == Some(self.windows[at].serial) {
            self.follow = Default::default();
        }
        if !self.windows.iter().any(|w| w.pack_id == pack_id && w.map_id == next_id) {
            self.serial += 1;
            self.windows[at].move_to(&next_id, self.serial, &self.cameras);
        }
        // A map that has its own window already is brought forward instead.
        if let Some(target) = self.windows.iter_mut().find(|w| w.pack_id == pack_id && w.map_id == next_id) {
            target.raise = true;
            self.focus = Some(target.serial);
        }
        self.pick(project, &pack_id, &next_id);
    }
}
