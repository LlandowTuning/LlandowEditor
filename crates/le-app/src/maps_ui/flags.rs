//! Flags on maps: "to check" and "done", for working through a file's maps.
//!
//! Favourites are the user's and stay on this computer. A flag is about the
//! work on one project, so it is the project's: `map-flags.json` in its
//! folder (`le_core::project::map_flags`), which goes wherever the project
//! goes. It is set from the map list's menu, a map window's header and by
//! key, and shows as a small mark in the list and the manager.

use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use eframe::egui::{self, Pos2, Stroke, Ui, Vec2};
use le_core::maps::Pack;
use le_core::project::Project;
use le_core::project::map_flags::{Flag, MapFlags};

use super::{MapWindow, MapsUi, WindowRequest};
use crate::keymap::Action;
use crate::maps_ui::filter::Flagged;
use crate::maps_ui::list::MapIndex;

/// How many times this program has saved flags. Every list of the same
/// project reads them again when it moves on, whichever window saved.
static SAVES: AtomicU64 = AtomicU64::new(0);

/// The key of each flag. The key again takes the flag off.
const KEYS: [(Action, Flag); 2] = [(Action::FlagToCheck, Flag::ToCheck), (Action::FlagDone, Flag::Done)];

/// The flags of the project a map list shows.
#[derive(Default)]
pub(crate) struct Flags {
    /// The project they were read for: its ID and its folder.
    source: Option<(String, PathBuf)>,
    saves: u64,
    file: MapFlags,
    /// Why the project's file cannot be used; nothing is flagged then.
    problem: Option<String>,
    /// Moves on whenever the flags may have changed.
    revision: u64,
    /// The revision the list's filter last worked with.
    applied: u64,
    counts: Option<((u64, u64, usize), (usize, usize))>,
}

impl Flags {
    fn read_for(&self, project: &Project) -> bool {
        self.source.as_ref().is_some_and(|(id, root)| *id == project.manifest().project_id && root == project.root())
            && self.saves == SAVES.load(Ordering::Relaxed)
    }

    /// Read the project's flags when they are not the ones held. The file is
    /// only read when the project changes or flags were saved.
    pub(crate) fn load(&mut self, project: &Project) {
        if self.read_for(project) {
            return;
        }
        self.source = Some((project.manifest().project_id.clone(), project.root().to_owned()));
        self.saves = SAVES.load(Ordering::Relaxed);
        match MapFlags::load(project.root()) {
            Ok(file) => (self.file, self.problem) = (file, None),
            Err(e) => (self.file, self.problem) = (MapFlags::default(), Some(e.to_string())),
        }
        self.revision = self.revision.wrapping_add(1);
        self.counts = None;
    }

    /// The list's filter has seen the flags as they are now.
    pub(crate) fn fresh(&self, project: &Project) -> bool {
        self.read_for(project) && self.applied == self.revision
    }

    /// Add the maps the flag filter hides to `hidden`. As the other filters,
    /// it leaves the maps of other memories alone.
    pub(crate) fn hide(&mut self, filter: Flagged, packs: &[(&Pack, bool)], element: Option<&str>, hidden: &mut HashSet<MapIndex>) {
        self.applied = self.revision;
        if filter == Flagged::All {
            return;
        }
        for (pi, (pack, _)) in packs.iter().enumerate() {
            for (mi, map) in pack.maps.iter().enumerate() {
                if element.is_none_or(|id| map.element_id == id) && !filter.keeps(self.file.get(&pack.pack_id, &map.map_id)) {
                    hidden.insert((pi, mi));
                }
            }
        }
    }

    pub(crate) fn of(&self, pack_id: &str, map_id: &str) -> Option<Flag> {
        self.file.get(pack_id, map_id)
    }

    /// Flag `maps` (pack ID, map ID), or take their flags off, and save.
    pub(crate) fn set(&mut self, project: &Project, maps: &[(String, String)], flag: Option<Flag>) -> Result<(), String> {
        if !project.is_writable() {
            return Err("This project is open read-only, so its flags cannot be changed.".into());
        }
        let change = |file: &mut MapFlags| maps.iter().for_each(|(pack, map)| file.set(pack, map, flag));
        let saved = MapFlags::update(project.root(), change).map_err(|e| format!("The flags were not saved. {e}"))?;
        (self.file, self.problem) = (saved, None);
        self.source = Some((project.manifest().project_id.clone(), project.root().to_owned()));
        self.saves = SAVES.fetch_add(1, Ordering::Relaxed) + 1;
        self.revision = self.revision.wrapping_add(1);
        self.counts = None;
        Ok(())
    }

    /// A map moved to another pack is flagged there as it was. The flag stays
    /// on the old place too, where undo puts the map back.
    pub(crate) fn follow_move(&mut self, project: &Project, from: (&str, &str), to: (String, String)) {
        if let Some(flag) = self.of(from.0, from.1) {
            // The move itself is saved; a flag that could not follow is not worth failing it.
            let _ = self.set(project, &[to], Some(flag));
        }
    }

    /// How many maps of the memory in view are to check, and how many done.
    /// Counted once for each change of the maps or the flags.
    fn counts(&mut self, project: &Project) -> (usize, usize) {
        let key = (project.pack_generation(), self.revision, project.active_index());
        if let Some((_, counts)) = self.counts.filter(|(of, _)| *of == key) {
            return counts;
        }
        let element = &project.active_element().element_id;
        let mut counts = (0, 0);
        for (pack, _) in project.pack_list() {
            counts = pack.maps.iter().filter(|m| m.element_id == *element).fold(counts, |n, m| self.add(n, &pack.pack_id, &m.map_id));
        }
        self.counts = Some((key, counts));
        counts
    }

    fn add(&self, (to_check, done): (usize, usize), pack_id: &str, map_id: &str) -> (usize, usize) {
        match self.of(pack_id, map_id) {
            Some(Flag::ToCheck) => (to_check + 1, done),
            Some(Flag::Done) => (to_check, done + 1),
            None => (to_check, done),
        }
    }

    /// "12 to check, 30 done" under the list's search line, while any map is
    /// flagged. A click shows only the maps still to check, and all again.
    pub(crate) fn count_line(&mut self, ui: &mut Ui, project: &Project, filter: &mut Flagged) {
        self.load(project);
        if let Some(problem) = &self.problem {
            ui.add(egui::Label::new(egui::RichText::new("Map flags cannot be read").small().color(ui.visuals().warn_fg_color)).truncate())
                .on_hover_text(problem);
            return;
        }
        let counts = self.counts(project);
        if counts == (0, 0) {
            return;
        }
        let text = egui::RichText::new(count_text(counts)).small().weak();
        let tip = if *filter == Flagged::ToCheck { "Click to show all maps again." } else { "Click to show only the maps still to check." };
        let label =
            ui.add(egui::Label::new(text).sense(egui::Sense::click())).on_hover_text(format!("Flags on this project's maps. {tip}"));
        if label.clicked() {
            *filter = if *filter == Flagged::ToCheck { Flagged::All } else { Flagged::ToCheck };
        }
    }

    /// ", 3 to check, 5 done" for the maps of one pack, or nothing.
    pub(crate) fn pack_counts(&self, pack: &Pack) -> String {
        let counts = pack.maps.iter().fold((0, 0), |n, m| self.add(n, &pack.pack_id, &m.map_id));
        if counts == (0, 0) { String::new() } else { format!("  ·  {}", count_text(counts)) }
    }

    /// Room before a map's name in the manager, with the mark of a flagged
    /// map in it. There is no room while the pack has no flag, so its names
    /// stay where they were; with one, every name of the pack moves alike.
    pub(crate) fn mark_before(&self, ui: &mut Ui, room: bool, pack_id: &str, map_id: &str) {
        if !room {
            return;
        }
        let (rect, _) = ui.allocate_exact_size(Vec2::new(12.0, 14.0), egui::Sense::hover());
        if let Some(flag) = self.of(pack_id, map_id) {
            paint(ui.painter(), rect.center(), flag);
        }
    }

    /// The flag choices in a map's menu in the list: for that map, or for the
    /// whole selection when the map is part of it. Returns what went wrong.
    pub(crate) fn menu(
        &mut self,
        ui: &mut Ui,
        project: &Project,
        key: MapIndex,
        selection: &BTreeSet<MapIndex>,
        packs: &[(&Pack, bool)],
    ) -> Option<String> {
        let keys: Vec<MapIndex> = if selection.contains(&key) { selection.iter().copied().collect() } else { vec![key] };
        let id = |(pi, mi): MapIndex| {
            let pack = packs.get(pi)?.0;
            Some((pack.pack_id.clone(), pack.maps.get(mi)?.map_id.clone()))
        };
        let now = id(key).and_then(|(pack, map)| self.of(&pack, &map));
        let title = if keys.len() > 1 { format!("Flag {} maps", keys.len()) } else { "Flag".to_owned() };
        let mut problem = None;
        ui.menu_button(title, |ui| {
            if let Some(flag) = choices(ui, now, project.is_writable()) {
                let maps: Vec<_> = keys.iter().filter_map(|k| id(*k)).collect();
                problem = self.set(project, &maps, flag).err();
                ui.close();
            }
        });
        problem
    }
}

fn count_text((to_check, done): (usize, usize)) -> String {
    match (to_check, done) {
        (n, 0) => format!("{n} to check"),
        (0, n) => format!("{n} done"),
        (a, b) => format!("{a} to check, {b} done"),
    }
}

/// The three choices, the one in force marked, with their keys. Returns the
/// choice made.
fn choices(ui: &mut Ui, now: Option<Flag>, writable: bool) -> Option<Option<Flag>> {
    let hint = crate::chrome::key_hints(ui);
    let mut chosen = None;
    let all = [(None, "No flag".to_owned())].into_iter().chain(KEYS.map(|(action, flag)| (Some(flag), hint(action, flag.label()))));
    for (flag, text) in all {
        let item = ui
            .add_enabled(writable, egui::RadioButton::new(now == flag, text))
            .on_disabled_hover_text("This project is open read-only, so its flags cannot be changed.");
        if item.clicked() {
            chosen = Some(flag);
        }
    }
    chosen
}

/// The flag whose key was pressed this frame.
fn pressed(ctx: &egui::Context) -> Option<Flag> {
    let keys = crate::keymap::get(ctx);
    KEYS.into_iter().find(|(action, _)| keys.pressed(ctx, *action)).map(|(_, flag)| flag)
}

/// The small mark of a flag: a pennant for "to check", a tick for "done".
pub(crate) fn paint(painter: &egui::Painter, at: Pos2, flag: Flag) {
    let palette = crate::theme::pal();
    match flag {
        Flag::ToCheck => {
            let colour = palette.warning();
            let top = at + Vec2::new(-3.0, -5.0);
            painter.line_segment([top, at + Vec2::new(-3.0, 5.0)], Stroke::new(1.3, colour));
            let pennant = vec![top, at + Vec2::new(4.5, -2.25), at + Vec2::new(-3.0, 0.5)];
            painter.add(egui::Shape::convex_polygon(pennant, colour, Stroke::NONE));
        }
        Flag::Done => {
            let stroke = Stroke::new(1.6, palette.success());
            let turn = at + Vec2::new(-1.2, 3.2);
            painter.line_segment([at + Vec2::new(-4.2, 0.2), turn], stroke);
            painter.line_segment([turn, at + Vec2::new(4.4, -3.6)], stroke);
        }
    }
}

/// The flag button in a map window's header, and the flag keys while the
/// window has the keyboard. True when it was used.
pub(super) fn header_button(ui: &mut Ui, now: Option<Flag>, win: &mut MapWindow, focused: bool, writable: bool) -> bool {
    let typing = ui.ctx().text_edit_focused();
    // The key again on a map that has the flag takes it off.
    let mut ask = if focused && !typing { pressed(ui.ctx()).map(|flag| (now != Some(flag)).then_some(flag)) } else { None };
    let button =
        ui.button(now.map_or("Flag", Flag::label)).on_hover_text("Flag this map as to check or done. The flag is kept in the project.");
    let mut took = button.clicked();
    egui::Popup::menu(&button).show(|ui| {
        if let Some(flag) = choices(ui, now, writable) {
            ask = Some(flag);
            ui.close();
        }
    });
    if let Some(flag) = ask {
        win.requests.request(WindowRequest::Flag(flag));
        took = true;
    }
    took
}

impl MapsUi {
    /// Carry out what the map windows asked for their flags.
    pub(super) fn window_flags(&mut self, windows: &mut [MapWindow], project: &Project) {
        for w in windows {
            if let Some(WindowRequest::Flag(flag)) = w.requests.take_if(|r| matches!(r, WindowRequest::Flag(_)))
                && let Err(e) = self.hidden_cache.flags.set(project, &[(w.pack_id.clone(), w.map_id.clone())], flag)
            {
                self.problem = Some(e);
            }
        }
    }

    /// The flag keys in the map list, when no map window has the keyboard:
    /// they flag the selected maps, or else the map picked in the list.
    pub(super) fn list_flag_keys(&mut self, ctx: &egui::Context, project: &Project) {
        if self.focus.is_some() || ctx.text_edit_focused() || self.batch.open() || self.selection_tools.open() || self.form.is_some() {
            return;
        }
        // The selection can be thousands of maps: it is only gathered for a key press.
        let Some(flag) = pressed(ctx) else { return };
        let packs: Vec<_> = project.pack_list().collect();
        let id = |&(pi, mi): &MapIndex| {
            let pack: &Pack = packs.get(pi)?.0;
            Some((pack.pack_id.clone(), pack.maps.get(mi)?.map_id.clone()))
        };
        let mut maps: Vec<(String, String)> = self.batch.keys().iter().filter_map(id).collect();
        if maps.is_empty() {
            maps.extend(self.picked.clone());
        }
        if maps.is_empty() {
            self.problem = Some("No map is picked in the list, so there is nothing to flag.".into());
            return;
        }
        let flags = &mut self.hidden_cache.flags;
        // The key again on maps that all have the flag takes it off.
        let all = maps.iter().all(|(pack, map)| flags.of(pack, map) == Some(flag));
        if let Err(e) = flags.set(project, &maps, (!all).then_some(flag)) {
            self.problem = Some(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Key, Modifiers};
    use egui_kittest::{Harness, kittest::Queryable};
    use le_core::maps::{MapDef, Origin};

    use super::*;
    use crate::grid::HexGrid;
    use crate::maps_ui::MapPreferences;

    fn list(project: Project) -> Harness<'static, (MapsUi, Project, HexGrid)> {
        let grid = HexGrid::new(le_core::Image::new(vec![0; 64]));
        crate::test_harness().with_size([640.0, 480.0]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (maps, project, grid): &mut (MapsUi, Project, HexGrid)| {
                maps.list_panel(ui, Some(project), grid, &mut MapPreferences::default(), |_| {});
            },
            (MapsUi::new(), project, grid),
        )
    }

    #[test]
    fn a_flag_set_by_key_is_marked_counted_filtered_and_there_when_the_project_opens_again() {
        let dir = crate::services::extensions::tests::TempDir::new("map-flags-list");
        let root = dir.0.join("Maps.ltproj");
        let mut project = Project::create(&root, "Maps", vec![0; 64]).unwrap();
        let mut pack = Pack::new(crate::maps_ui::DEFAULT_PACK_NAME, Origin::User);
        let element = project.manifest().elements[0].element_id.clone();
        for (name, at) in [("Torque", 16), ("Pressure", 32), ("Idle", 48)] {
            pack.maps.push(MapDef::new(name, &element, at, 1, 1, le_core::DataMode::U8));
        }
        project.save_pack(pack).unwrap();
        let mut h = list(project);
        h.run();
        for (map, key) in [("Torque", Key::T), ("Pressure", Key::D)] {
            h.get_by_label(map).click();
            h.run();
            h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, key);
            h.run();
        }
        assert_eq!(h.state().0.problem, None);
        h.get_by_label("Torque: flagged to check");
        h.get_by_label("Pressure: flagged done");
        h.get_by_label("Idle");
        // The count is also the short way to the maps still to check.
        h.get_by_label("1 to check, 1 done").click();
        h.run();
        h.run();
        h.get_by_label("Torque: flagged to check");
        assert!(h.query_by_label("Pressure: flagged done").is_none() && h.query_by_label("Idle").is_none());
        // The flags are the project's: whoever opens it next has them.
        drop(h);
        let mut h = list(Project::open(&root).unwrap());
        h.run();
        h.get_by_label("1 to check, 1 done");
        h.get_by_label("Torque: flagged to check");
        h.get_by_label("Pressure: flagged done");
    }
}
