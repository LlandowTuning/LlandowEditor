//! The maps the user ticked to find and replace in. The list walks every map of
//! the project, so it is kept until the maps, the memories searched or the
//! filter box change.

use super::*;

/// A map, by its pack and its own ID.
type MapKey = (String, String);

struct Row {
    key: MapKey,
    label: String,
}

/// What the list was made from, and what came of it.
struct Listed {
    session: ImageSession,
    generation: Option<u64>,
    /// The memories whose maps are listed.
    elements: Vec<String>,
    filter: String,
    /// Every map that could be searched.
    all: Vec<MapKey>,
    /// Those the filter box lets through.
    shown: Vec<Row>,
}

#[derive(Default)]
pub(super) struct Chosen {
    ids: Arc<HashSet<MapKey>>,
    /// Steps at every change of `ids`, so nothing compares the set each frame.
    revision: u64,
    filter: String,
    listed: Option<Listed>,
    /// How many of the listed maps are ticked, at which revision.
    ticked: Option<(u64, usize)>,
    #[cfg(test)]
    pub(super) listings: usize,
}

impl Chosen {
    pub(super) fn contains(&self, pack: &str, map: &str) -> bool {
        // Borrowed pairs cannot be looked up in a set of owned ones.
        self.ids.contains(&(pack.to_owned(), map.to_owned()))
    }

    pub(super) fn ids(&self) -> Arc<HashSet<MapKey>> {
        self.ids.clone()
    }

    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn set(&mut self, keys: impl IntoIterator<Item = MapKey>, on: bool) {
        let ids = Arc::make_mut(&mut self.ids);
        let mut changed = false;
        for key in keys {
            changed |= if on { ids.insert(key) } else { ids.remove(&key) };
        }
        self.revision += u64::from(changed);
    }

    fn clear(&mut self) {
        if !self.ids.is_empty() {
            self.ids = Arc::default();
            self.revision += 1;
        }
    }

    /// Bring the list up to date with what it is made from.
    fn list(&mut self, session: ImageSession, maps: &ShownMaps<'_>, elements: &[(&str, &str)]) {
        let current = self.listed.as_ref().is_some_and(|l| {
            maps.generation.is_some()
                && l.generation == maps.generation
                && l.session == session
                && l.filter == self.filter
                && l.elements.iter().map(String::as_str).eq(elements.iter().map(|e| e.0))
        });
        if current {
            return;
        }
        #[cfg(test)]
        {
            self.listings += 1;
        }
        let mut all = Vec::new();
        let mut shown = Vec::new();
        for &(element, name) in elements {
            for &(pack, enabled) in maps.packs {
                // A hidden pack's maps are not searched.
                if !enabled {
                    continue;
                }
                for map in pack.maps.iter().filter(|m| m.element_id == element) {
                    let key = (pack.pack_id.clone(), map.map_id.clone());
                    all.push(key.clone());
                    if !crate::maps_ui::matches_filter(map, &self.filter) {
                        continue;
                    }
                    let id = if map.symbol.is_empty() { String::new() } else { format!("  {}", map.symbol) };
                    let memory = if elements.len() > 1 { format!("  · {name}") } else { String::new() };
                    shown.push(Row { key, label: format!("{}{id}   {:08X}{memory}", map.name, map.address) });
                }
            }
        }
        self.listed = Some(Listed {
            session,
            generation: maps.generation,
            elements: elements.iter().map(|e| e.0.to_owned()).collect(),
            filter: self.filter.clone(),
            all,
            shown,
        });
        self.ticked = None;
    }

    /// How many maps are ticked, and of how many.
    fn count(&mut self) -> (usize, usize) {
        let Some(listed) = &self.listed else { return (0, 0) };
        if self.ticked.is_none_or(|(at, _)| at != self.revision) {
            self.ticked = Some((self.revision, listed.all.iter().filter(|key| self.ids.contains(*key)).count()));
        }
        (self.ticked.map_or(0, |t| t.1), listed.all.len())
    }

    fn show(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let l = ui.label("Filter maps");
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("as Search maps, such as boost or id:KF")
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(l.id);
        });
        let (mut tick, mut untick) = (false, false);
        let (ticked, total) = self.count();
        let shown = self.listed.as_ref().map_or(0, |l| l.shown.len());
        ui.horizontal_wrapped(|ui| {
            tick = ui.add_enabled(shown > 0, egui::Button::new("Tick all shown")).clicked();
            untick = ui.add_enabled(!self.ids.is_empty(), egui::Button::new("Untick all")).clicked();
            ui.label(format!("{ticked} of {total} map{} ticked", if total == 1 { "" } else { "s" }));
        });
        if tick && let Some(listed) = &self.listed {
            let keys: Vec<_> = listed.shown.iter().map(|row| row.key.clone()).collect();
            self.set(keys, true);
        }
        if untick {
            self.clear();
        }
        let mut flipped = None;
        match &self.listed {
            Some(listed) if listed.all.is_empty() => {
                ui.weak("This file has no maps: maps live in a project's packs.");
            }
            Some(listed) if listed.shown.is_empty() => {
                ui.weak("No map matches the filter.");
            }
            Some(listed) => {
                let row_height = ui.spacing().interact_size.y;
                egui::ScrollArea::vertical().id_salt("chosen-maps").max_height(150.).auto_shrink([false, true]).show_rows(
                    ui,
                    row_height,
                    listed.shown.len(),
                    |ui, rows| {
                        for row in &listed.shown[rows] {
                            let mut on = self.ids.contains(&row.key);
                            if ui.checkbox(&mut on, &row.label).changed() {
                                flipped = Some((row.key.clone(), on));
                            }
                        }
                    },
                );
            }
            None => {}
        }
        if let Some((key, on)) = flipped {
            self.set([key], on);
        }
        if total > 0 && self.count().0 == 0 {
            ui.colored_label(ui.visuals().warn_fg_color, "Tick the maps to search in.");
        }
    }
}

impl FindDialog {
    /// The search is limited to the ticked maps.
    pub(super) fn by_chosen(&self) -> bool {
        self.map_where == MapWhere::Inside && self.only_chosen
    }

    /// The list to tick maps in, for the memories this search reads.
    pub(super) fn chosen_box(&mut self, ui: &mut egui::Ui, session: ImageSession, maps: &ShownMaps<'_>, elements: &[Memory<'_>]) {
        if !self.by_chosen() {
            return;
        }
        let every = self.element_scope == ElementScope::All && self.tab != Tab::Difference && self.across == Across::Here;
        let memories: Vec<(&str, &str)> = match maps.element {
            _ if every && elements.len() > 1 => elements.iter().map(|m| (m.id, m.name)).collect(),
            Some(element) => vec![(element, "")],
            None => Vec::new(),
        };
        self.chosen.list(session, maps, &memories);
        self.chosen.show(ui);
    }
}

#[cfg(test)]
mod tests;
