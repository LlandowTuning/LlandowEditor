//! A navigation-only view of each project's enabled map packs. Each tree
//! scrolls independently, so thousands of maps in A never push B off screen.
//!
//! Two versions of one project share their maps: [`MapList::show`] draws the
//! one panel for that case. Two separate projects get a list beside each
//! file instead (`side_lists.rs`), built from the same trees prepared here.
use std::collections::HashSet;
use std::path::PathBuf;

use eframe::egui::{self, Align, Layout, RichText, Ui};
use le_core::project::Project;

use super::CompareWindow;
use crate::grid::HexGrid;
use crate::{
    kit,
    maps_ui::{self, BrowseRow, MapFilterCache, MapListControls},
    theme,
};

#[derive(Default)]
pub(super) struct MapList {
    pub(super) trees: [Tree; 2],
    /// The two sides are versions of one project (one panel), not two projects.
    pub(super) shared: bool,
    only: Option<usize>,
    /// The search, filters and view shared by both lists.
    pub(super) controls: MapListControls,
    /// The state marks, selections and chips of the two side lists.
    pub(super) sides: super::side_lists::SideLists,
}

/// One project's tree of maps, as rows ready to draw.
#[derive(Default)]
pub(super) struct Tree {
    source: PathBuf,
    pub(super) cache: MapFilterCache,
    pub(super) controls: MapListControls,
    pub(super) folds_changed: bool,
    pub(super) folded: HashSet<String>,
    pub(super) search_folded: HashSet<String>,
    pub(super) last_active: Option<String>,
    pub(super) rows: Vec<BrowseRow>,
    /// Maps counted under the packs, after the search and filters.
    pub(super) count: usize,
}

impl CompareWindow {
    /// Read the definitions before the window borrows both panes mutably.
    /// `offset` is the link's: byte `a` of the first file is byte `a + offset`
    /// of the second (it places each map in the other project for the marks).
    pub(crate) fn prepare_maps(
        &mut self,
        sources: [Option<(&Project, &HexGrid, Option<&str>)>; 2],
        offset: i64,
        prefs: &maps_ui::MapPreferences,
    ) {
        let list = &mut self.map_list;
        list.shared =
            matches!(sources, [Some((a, ga, _)), Some((b, gb, _))] if a.root() == b.root() && ga.element_index == gb.element_index);
        if list.shared {
            list.sides.clear();
        } else {
            list.sides.prepare(sources, offset);
        }
        for (side, source) in sources.into_iter().enumerate() {
            if list.shared && side != self.active {
                continue;
            }
            let tree = &mut list.trees[if list.shared { 0 } else { side }];
            if let Some((project, grid, draft)) = source {
                tree.prepare(project, grid, draft, side, &list.controls, prefs);
            } else {
                *tree = Tree::default();
            }
        }
    }
}

impl Tree {
    fn prepare(
        &mut self,
        project: &Project,
        grid: &HexGrid,
        draft: Option<&str>,
        side: usize,
        controls: &MapListControls,
        prefs: &maps_ui::MapPreferences,
    ) {
        if self.source != project.root() {
            *self = Self { source: project.root().to_owned(), ..Self::default() };
        }
        let changed = self.cache.personal.prepare(project, prefs, true);
        if !changed
            && !self.folds_changed
            && self.controls == *controls
            && self.cache.current(&controls.filters, project, draft, side, grid)
        {
            return;
        }
        if self.controls.search != controls.search
            || self.controls.filters != controls.filters
            || self.controls.personal_view != controls.personal_view
        {
            self.search_folded.clear();
        }
        self.folds_changed = false;
        self.controls.clone_from(controls);
        let packs: Vec<_> = project.pack_list().filter(|(_, enabled)| *enabled).collect();
        self.cache.refresh(&controls.filters, project, draft, side, grid, &packs);
        let filtering = controls.filtering();
        let folded = if filtering { &self.search_folded } else { &self.folded };
        let Some(element) = project.manifest().elements.get(grid.element_index) else {
            *self = Self::default();
            return;
        };
        let rows = controls.rows(&packs, &element.element_id, &self.cache, folded);
        self.rows.clear();
        self.count = 0;
        for row in rows {
            let item = match row {
                // The comparison browser uses the flat pack list.
                crate::maps_ui::list::Row::Section { .. } | crate::maps_ui::list::Row::Diagnostics { .. } => continue,
                crate::maps_ui::list::Row::Pack { pi, count, .. } => {
                    if filtering && count == 0 {
                        continue;
                    }
                    self.count += count;
                    let pack = packs[pi].0;
                    BrowseRow::Heading { key: pack.pack_id.clone(), text: pack.display_name().into_owned(), depth: 0, count, group: None }
                }
                crate::maps_ui::list::Row::Folder { pi, path, depth, count } => BrowseRow::Heading {
                    key: crate::maps_ui::list::folder_key(&packs[pi].0.pack_id, &path),
                    text: crate::maps_ui::list::leaf(&path).into(),
                    depth,
                    count,
                    group: None,
                },
                crate::maps_ui::list::Row::Map { pi, mi, depth, .. } => {
                    let (pack, map) = (packs[pi].0, &packs[pi].0.maps[mi]);
                    let flag = self.cache.flags.of(&pack.pack_id, &map.map_id);
                    let marks = crate::maps_ui::list::Marks { flag, ..self.cache.personal.marks((pi, mi)) };
                    BrowseRow::map(map, depth, controls.show_ids, marks)
                }
                crate::maps_ui::list::Row::Group { pi, kind, count } => BrowseRow::Heading {
                    key: kind.fold_key(&packs[pi].0.pack_id),
                    text: kind.label().into(),
                    depth: 1,
                    count,
                    group: Some(kind),
                },
            };
            self.rows.push(item);
        }
    }

    fn show(&mut self, ui: &mut Ui, grid: &HexGrid, badge: &str, title: &str, active: bool) -> Option<usize> {
        let p = theme::pal();
        ui.horizontal(|ui| {
            kit::side_badge(ui, badge, active);
            let count = format!("{} map{}", self.count, if self.count == 1 { "" } else { "s" });
            let room = (ui.available_width() - 78.0).max(1.0);
            ui.scope(|ui| {
                ui.set_max_width(room);
                ui.add(egui::Label::new(RichText::new(title).font(crate::chrome::semibold(12.5)).color(p.ink)).truncate())
                    .on_hover_text(title);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.small(count);
            });
        });
        if self.rows.is_empty() {
            ui.weak(if self.controls.filtering() { "No matching maps." } else { "No maps in enabled packs." });
            return None;
        }

        let width = maps_ui::address_width(ui, grid);
        let active_id = grid.active_map().map(|m| m.map_id.as_str());
        let mut jump = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        let folded = if self.controls.filtering() { &mut self.search_folded } else { &mut self.folded };
        let mut scroll = egui::ScrollArea::vertical().id_salt("tree").auto_shrink(false);
        if self.last_active.as_deref() != active_id {
            self.last_active = active_id.map(String::from);
            if let Some(id) = active_id
                && let Some(i) = self.rows.iter().position(|row| matches!(row, BrowseRow::Map { id: key, .. } if key == id))
            {
                // Reveal a map reached from the file strip or keyboard, even
                // when its row was outside the virtualised list.
                scroll = scroll.vertical_scroll_offset((i as f32 * maps_ui::LIST_ROW_H - ui.available_height() * 0.5).max(0.0));
            }
        }
        scroll.show_rows(ui, maps_ui::LIST_ROW_H, self.rows.len(), |ui, visible| {
            for row in &self.rows[visible] {
                if row.clicked(ui, width, &grid.colours, active_id, folded) {
                    match row {
                        BrowseRow::Heading { key, .. } => {
                            if !folded.remove(key) {
                                folded.insert(key.clone());
                            }
                            self.folds_changed = true;
                            ui.ctx().request_repaint();
                        }
                        BrowseRow::Map { start, .. } => jump = Some(*start),
                    }
                }
            }
        });
        jump
    }
}

impl MapList {
    pub(super) fn new(defaults: &MapListControls) -> Self {
        // Take the opening editor's options once. Compare owns its own search
        // and changing its filters never rewrites the editor's preferences.
        Self { controls: MapListControls { search: String::new(), ..defaults.clone() }, ..Default::default() }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        titles: [&str; 2],
        grids: &[HexGrid; 2],
        active: usize,
        across: bool,
    ) -> (bool, Option<(usize, usize)>) {
        let mut close = false;
        let mut jump = None;
        let max_width = (ui.available_width() - if across { 380.0 } else { 240.0 }).max(180.0);
        egui::Panel::left("compare-map-list")
            .resizable(true)
            .default_size(290.0_f32.min(max_width))
            .min_size(180.0)
            .max_size(max_width)
            .frame(egui::Frame::new().fill(ui.visuals().panel_fill).inner_margin(6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Maps").font(crate::chrome::semibold(15.0)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = kit::mini(ui, crate::chrome::icon::CLOSE, "Close map list", false, true).clicked();
                    });
                });
                let hidden = match (self.shared, self.only) {
                    (true, _) => self.trees[0].cache.hidden.len(),
                    (false, Some(i)) => self.trees[i].cache.hidden.len(),
                    (false, None) => self.trees.iter().map(|t| t.cache.hidden.len()).sum(),
                };
                self.controls.show(ui, hidden, "Each side uses its own ECU family.");
                if !self.shared {
                    let tabs =
                        [kit::TabItem::new(None, "Both"), kit::TabItem::new(Some(0), "A only"), kit::TabItem::new(Some(1), "B only")];
                    if let Some(choice) = kit::tabs(ui, self.only, &tabs) {
                        self.only = choice;
                    }
                }
                let split = !self.shared && self.only.is_none();
                let height = if split { (ui.available_height() - ui.spacing().item_spacing.y) / 2.0 } else { ui.available_height() };
                for side in 0..2 {
                    if self.shared && side != active || !self.shared && self.only.is_some_and(|i| i != side) {
                        continue;
                    }
                    let index = if self.shared { 0 } else { side };
                    let badge = ["A", "B"][side];
                    let size = egui::vec2(ui.available_width(), height.max(0.0));
                    ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                        ui.set_min_size(size);
                        ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
                        ui.push_id(("maps-of", index), |ui| {
                            ui.separator();
                            if let Some(at) = self.trees[index].show(ui, &grids[side], badge, titles[side], side == active) {
                                jump = Some((side, at));
                            }
                        });
                    });
                }
            });
        (close, jump)
    }
}
