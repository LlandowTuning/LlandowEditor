//! Which maps of one list are selected, and what a click does to the
//! selection. Pure: no window, no drawing, so it is tested on plain lists.
//!
//! The rules are those of a file list:
//!
//! * a plain click selects just that map (and the caller jumps to it);
//! * Ctrl+click adds the map to the selection, or removes it when it is there;
//! * Shift+click selects the run of maps between the last clicked map (the
//!   *anchor*) and this one, in the order the list shows them, replacing what
//!   was selected;
//! * Ctrl+A selects every map the list shows.
//!
//! "The order the list shows" is passed in by the caller as `order`: the IDs of
//! the visible maps, top to bottom, after the search and the state chips have
//! been applied. A selected map that is no longer in the project is dropped by
//! [`Selection::retain`].

use std::collections::HashSet;

/// How a click changes the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// Just this map.
    Plain,
    /// Add or remove this map (Ctrl).
    Toggle,
    /// The run from the anchor to this map (Shift).
    Range,
}

impl Click {
    /// The kind of click for the keys held: Shift wins over Ctrl, as in a file list.
    pub fn of(command: bool, shift: bool) -> Click {
        if shift {
            Click::Range
        } else if command {
            Click::Toggle
        } else {
            Click::Plain
        }
    }
}

/// The selected maps of one list, by map ID.
#[derive(Default)]
pub struct Selection {
    ids: HashSet<String>,
    /// The map the next Shift+click measures from.
    anchor: Option<String>,
}

impl Selection {
    pub fn contains(&self, id: &str) -> bool {
        self.ids.contains(id)
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn clear(&mut self) {
        self.ids.clear();
        self.anchor = None;
    }

    /// Apply a click on map `id`. Returns true when the click should also
    /// take the hex view to the map (only a plain click does).
    pub fn click(&mut self, id: &str, how: Click, order: &[String]) -> bool {
        match how {
            Click::Plain => {
                self.ids.clear();
                self.ids.insert(id.to_string());
                self.anchor = Some(id.to_string());
                true
            }
            Click::Toggle => {
                if !self.ids.remove(id) {
                    self.ids.insert(id.to_string());
                }
                self.anchor = Some(id.to_string());
                false
            }
            Click::Range => {
                let position = |wanted: &str| order.iter().position(|o| o == wanted);
                match (self.anchor.as_deref().and_then(position), position(id)) {
                    (Some(from), Some(to)) => {
                        self.ids = order[from.min(to)..=from.max(to)].iter().cloned().collect();
                    }
                    // No anchor in the list (nothing clicked yet, or it is filtered out): just this map.
                    _ => {
                        self.ids.clear();
                        self.ids.insert(id.to_string());
                        self.anchor = Some(id.to_string());
                    }
                }
                false
            }
        }
    }

    /// Select every map of `order` (Ctrl+A).
    pub fn select_all(&mut self, order: &[String]) {
        self.ids = order.iter().cloned().collect();
        self.anchor = order.first().cloned();
    }

    /// Select exactly these maps (the ribbon's "Select missing maps").
    pub fn replace(&mut self, ids: impl IntoIterator<Item = String>) {
        self.ids = ids.into_iter().collect();
        self.anchor = None;
    }

    /// Forget selected maps for which `keep` is false.
    pub fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.ids.retain(|id| keep(id));
        if self.anchor.as_deref().is_some_and(|a| !self.ids.contains(a)) {
            self.anchor = None;
        }
    }

    /// The selected IDs in the order of `order` (tests).
    #[cfg(test)]
    pub fn in_order(&self, order: &[String]) -> Vec<String> {
        order.iter().filter(|id| self.ids.contains(*id)).cloned().collect()
    }
}
