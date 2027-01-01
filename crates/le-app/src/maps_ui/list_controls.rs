//! The map browser toolbar and its selection rules, shared by the editor and Compare.
use super::*;
use crate::maps_ui::filter::{Changes, Content, Filter};
use crate::selection_look::{ink_on, mark_on};
use le_core::Image;
use std::sync::Arc;

#[derive(Clone, Default, PartialEq)]
pub(crate) struct MapListControls {
    pub search: String,
    pub filters: Filter,
    pub view_by: crate::maps_ui::list::ViewBy,
    pub personal_view: favourites::View,
    pub show_ids: bool,
    /// Per-editor visibility, independent of the project's saved pack switches.
    pub(crate) hidden_sources: HashSet<String>,
}

impl MapListControls {
    /// The editor has one tree. Keep its most frequent actions on one line,
    /// and move display preferences to a single popup. Compare keeps its
    /// existing two-pane toolbar.
    pub(super) fn show_editor(
        &mut self,
        ui: &mut Ui,
        cache: &MapFilterCache,
        prefs: &mut MapPreferences,
        sources: impl FnOnce() -> Vec<(String, String)>,
    ) -> bool {
        use crate::maps_ui::list::ViewBy;
        let before = self.clone();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            let filter_width = if self.filters.is_off() { 24. } else { 36. };
            let width = (ui.available_width() - filter_width - 2. * crate::kit::mini_width() - 9.).max(68.);
            ui.allocate_ui(Vec2::new(width, 26.), |ui| search_box(ui, &mut self.search));
            filter_button(ui, &mut self.filters);
            self.source_button(ui, sources);
            let custom = self.show_ids || self.view_by != ViewBy::Folders || self.personal_view != favourites::View::All;
            let button = crate::kit::mini(ui, glyph::BY_TYPE, "Map view", custom, true)
                .on_hover_text("Grouping, favourites, map IDs and protection");
            egui::Popup::from_toggle_button_response(&button).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                ui.set_width(208.);
                ui.strong("Map view");
                self.personal_view.show(ui, cache.personal.label());
                ui.separator();
                ui.radio_value(&mut self.view_by, ViewBy::Folders, "View by folders");
                ui.radio_value(&mut self.view_by, ViewBy::ItemType, "View by item type");
                ui.checkbox(&mut self.show_ids, "Show IDs");
                ui.separator();
                cache.personal.restriction_control(ui, prefs);
            });
        });
        if self.personal_view != favourites::View::All {
            let label = if self.personal_view == favourites::View::Favourites { "Favourites" } else { "Simple" };
            if ui.small_button(format!("{label}  ✕")).on_hover_text("Show all maps").clicked() {
                self.personal_view = favourites::View::All;
            }
        }
        cache.personal.set_view(prefs, self.personal_view);
        filter_chips(ui, &mut self.filters, cache.hidden.len());
        if *self != before {
            ui.ctx().request_repaint();
        }
        self.hidden_sources != before.hidden_sources
    }

    fn source_button(&mut self, ui: &mut Ui, sources: impl FnOnce() -> Vec<(String, String)>) {
        let button = crate::kit::mini(ui, glyph::PACK, "Map sources", !self.hidden_sources.is_empty(), true)
            .on_hover_text("Show or hide map sources in the list and hex view");
        egui::Popup::from_toggle_button_response(&button).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(224.);
            ui.strong("Show maps from");
            egui::ScrollArea::vertical().max_height(280.).show(ui, |ui| {
                for (key, title) in sources() {
                    let mut visible = !self.hidden_sources.contains(&key);
                    if ui.push_id(&key, |ui| ui.checkbox(&mut visible, title)).inner.changed() {
                        if visible {
                            self.hidden_sources.remove(&key);
                        } else {
                            self.hidden_sources.insert(key);
                        }
                    }
                }
            });
            ui.separator();
            if ui.add_enabled(!self.hidden_sources.is_empty(), egui::Button::new("Show all sources")).clicked() {
                self.hidden_sources.clear();
            }
        });
    }

    pub fn show(&mut self, ui: &mut Ui, hidden: usize, scope: &str) {
        let before = self.clone();
        // Keep every action reachable at the minimum sidebar width, even
        // when the filter badge and the search field's clear button show.
        let compact = ui.available_width() < 225.0;
        if compact {
            ui.horizontal(|ui| search_box(ui, &mut self.search));
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_toggle(ui, glyph::ID, "Show IDs", "Show each map's ID beside its name", self.show_ids) {
                    self.show_ids = !self.show_ids;
                }
                if icon_toggle(
                    ui,
                    glyph::BY_TYPE,
                    "View by item type",
                    "Group by constants, flags and tables",
                    self.view_by == crate::maps_ui::list::ViewBy::ItemType,
                ) {
                    self.view_by = crate::maps_ui::list::ViewBy::ItemType;
                }
                if icon_toggle(
                    ui,
                    glyph::FOLDER,
                    "View by folders",
                    "The packs' own folders",
                    self.view_by == crate::maps_ui::list::ViewBy::Folders,
                ) {
                    self.view_by = crate::maps_ui::list::ViewBy::Folders;
                }
                ui.add_space(4.0);
                filter_button(ui, &mut self.filters);
                if !compact {
                    ui.add_space(2.0);
                    search_box(ui, &mut self.search);
                }
            });
        });
        filter_chips(ui, &mut self.filters, hidden);
        self.personal_view.show(ui, scope);
        if *self != before {
            // Compare prepares its trees before borrowing the two panes.
            ui.ctx().request_repaint();
        }
    }

    pub fn filtering(&self) -> bool {
        !self.search.trim().is_empty() || !self.filters.is_off() || self.personal_view != favourites::View::All
    }

    pub fn rows(
        &self,
        packs: &[(&Pack, bool)],
        element: &str,
        cache: &MapFilterCache,
        folded: &HashSet<String>,
    ) -> Vec<crate::maps_ui::list::Row> {
        let keep = |(pi, mi): crate::maps_ui::list::MapIndex| {
            let m = &packs[pi].0.maps[mi];
            m.element_id == element
                && cache.personal.keeps(self.personal_view, (pi, mi))
                && !cache.hidden.contains(&(pi, mi))
                && matches_filter(m, &self.search)
        };
        match self.view_by {
            crate::maps_ui::list::ViewBy::Folders => crate::maps_ui::list::rows(packs, &keep, self.filtering(), folded),
            crate::maps_ui::list::ViewBy::ItemType => crate::maps_ui::list::rows_by_type(packs, &keep, folded),
        }
    }
}

/// One cache per project tree. Searching, folding, grouping and showing IDs
/// do not require reading any of the binary's cells again.
#[derive(Default)]
pub(crate) struct MapFilterCache {
    pub personal: favourites::PersonalMaps,
    /// The flags of the project's maps; the flag filter adds to `hidden`.
    pub flags: super::flags::Flags,
    pub(super) has_maps: bool,
    generation: Option<u64>,
    session: Option<crate::app::document::ImageSession>,
    image: Option<(usize, u64)>,
    saved_hash: Option<String>,
    element: usize,
    revision: u64,
    filters: Filter,
    pub hidden: HashSet<crate::maps_ui::list::MapIndex>,
}

impl MapFilterCache {
    /// Only content and change filters depend on bytes. Versions of the
    /// same project can have identical revisions and different images.
    fn image_key(filters: &Filter, side: usize, image: &Image) -> Option<(usize, u64)> {
        (filters.content != Content::All || filters.changes != Changes::All).then(|| (side, image.revision()))
    }

    /// Saving or overwriting a version can leave the live bytes and their
    /// revision untouched. The saved hash invalidates that cache entry.
    fn saved_hash<'a>(filters: &Filter, project: &'a Project, draft: Option<&str>, element: usize) -> Option<&'a str> {
        let id = match filters.changes {
            Changes::Unsaved => draft?,
            Changes::FromOriginal => &project.versions().original_version_id,
            _ => return None,
        };
        let element = &project.manifest().elements.get(element)?.element_id;
        Some(&project.version(id)?.elements.get(element)?.sha256)
    }

    pub fn current(&self, filters: &Filter, project: &Project, draft: Option<&str>, side: usize, grid: &HexGrid) -> bool {
        self.generation == Some(project.pack_generation())
            && self.flags.fresh(project)
            && self.filters == *filters
            && self.element == grid.element_index
            && self.session == Some(grid.session)
            && self.image == Self::image_key(filters, side, &grid.image)
            && self.saved_hash.as_deref() == Self::saved_hash(filters, project, draft, grid.element_index)
    }

    pub fn refresh(
        &mut self,
        filters: &Filter,
        project: &Project,
        draft: Option<&str>,
        side: usize,
        grid: &HexGrid,
        packs: &[(&Pack, bool)],
    ) {
        if !self.current(filters, project, draft, side, grid) {
            let baseline = match filters.changes {
                Changes::Unsaved => draft.and_then(|id| project.draft_base(id, grid.element_index)),
                Changes::FromOriginal => project.original(grid.element_index),
                _ => None,
            };
            self.element = grid.element_index;
            self.session = Some(grid.session);
            let element = project.manifest().elements.get(grid.element_index).map(|e| e.element_id.as_str());
            self.hidden = filters.hidden_against(packs, &grid.image, baseline, element);
            self.flags.load(project);
            self.flags.hide(filters.flag, packs, element, &mut self.hidden);
            self.filters.clone_from(filters);
            self.generation = Some(project.pack_generation());
            self.image = Self::image_key(filters, side, &grid.image);
            self.saved_hash = Self::saved_hash(filters, project, draft, grid.element_index).map(str::to_owned);
            self.revision += 1;
        }
    }
}

/// The editor includes disabled packs and uses their original indices.
/// Compare builds a different tree from enabled packs only.
pub(super) struct CachedRows {
    filter_revision: u64,
    session: crate::app::document::ImageSession,
    project_id: String,
    writable: bool,
    element: String,
    generation: u64,
    image: Option<(usize, u64)>,
    controls: MapListControls,
    folded: HashSet<String>,
    diagnostic_revision: Option<String>,
    pub(super) diagnostic_source: Option<le_core::project::diagnostics::DiagnosticSource>,
    pub(super) rows: Arc<Vec<list::Row>>,
}

impl MapsUi {
    pub(super) fn prepare_editor_list(&mut self, project: &Project, grid: &HexGrid, prefs: &MapPreferences) {
        // Reopening the same project read-only can reset its pack generation
        // without replacing the grid. Its old indices must not be reused.
        if self.row_cache.as_ref().is_some_and(|cache| {
            cache.session != grid.session || cache.project_id != project.manifest().project_id || cache.writable != project.is_writable()
        }) {
            self.row_cache = None;
            self.hidden_cache = MapFilterCache::default();
            self.changed_cache = Default::default();
        }
        if self.hidden_cache.personal.prepare(project, prefs, false) {
            // New favourites and family changes can affect row membership.
            self.row_cache = None;
        }
        // Look for definitions once per memory and pack revision, before
        // filtering. An empty search result must never hide its search box.
        let element = &project.active_element().element_id;
        if self.row_cache.as_ref().is_none_or(|cache| cache.element != *element || cache.generation != project.pack_generation()) {
            self.hidden_cache.has_maps = project.pack_list().any(|(p, _)| p.maps.iter().any(|m| m.element_id == *element));
        }
        self.controls.personal_view = self.hidden_cache.personal.view(prefs);
    }

    /// Share the row indices with the paint pass. All user actions are
    /// dispatched after the list has finished borrowing the current packs.
    pub(super) fn editor_rows(&mut self, project: &Project, grid: &HexGrid, packs: &[(&Pack, bool)]) -> Arc<Vec<list::Row>> {
        let element = &project.active_element().element_id;
        let generation = project.pack_generation();
        let diagnostic_revision = project.diagnostic_revision();
        let image = MapFilterCache::image_key(&self.controls.filters, 0, &grid.image);
        if let Some(cache) = &self.row_cache
            && cache.filter_revision == self.hidden_cache.revision
            && cache.element == *element
            && cache.generation == generation
            && cache.diagnostic_revision == diagnostic_revision
            && cache.image == image
            && cache.controls == self.controls
            && cache.folded == self.folded
        {
            return cache.rows.clone();
        }
        let mut rows = if self.hidden_cache.has_maps {
            self.controls.rows(packs, element, &self.hidden_cache, &self.folded)
        } else {
            // Empty packs and user-created folders remain editable even if
            // the last used view was Favourites or Item type.
            list::rows(packs, &|_| false, false, &self.folded)
        };
        if self.hidden_cache.has_maps && self.controls.personal_view != favourites::View::All {
            rows.retain(|r| !matches!(r, list::Row::Pack { count: 0, .. }));
        }
        let default = default_pack(project).and_then(|p| packs.iter().position(|(pack, _)| pack.pack_id == p.pack_id));
        let diagnostic_source = if let Some(cache) = &self.row_cache
            && cache.element == *element
            && cache.diagnostic_revision == diagnostic_revision
        {
            cache.diagnostic_source.clone()
        } else {
            project.diagnostic_source().ok().flatten()
        };
        let rows = Arc::new(map_tree::arrange(
            rows,
            packs,
            default,
            &self.map_providers,
            &self.folded,
            &self.controls.hidden_sources,
            diagnostic_source.as_ref(),
        ));
        self.row_cache = Some(CachedRows {
            diagnostic_revision,
            diagnostic_source,
            filter_revision: self.hidden_cache.revision,
            session: grid.session,
            project_id: project.manifest().project_id.clone(),
            writable: project.is_writable(),
            element: element.clone(),
            generation,
            image,
            controls: self.controls.clone(),
            folded: self.folded.clone(),
            rows: rows.clone(),
        });
        rows
    }
}

/// The colour of an icon or a label on the fill of something switched on. In
/// high contrast that fill is bright, and the accent colour would not show.
fn lit(p: crate::theme::Palette) -> Color32 {
    mark_on(p.accent, p.select)
}

/// A square icon button that stays lit while `on`. True when clicked.
fn icon_toggle(ui: &mut Ui, g: char, name: &str, tip: &str, on: bool) -> bool {
    let palette = crate::theme::pal();
    let (rect, r) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, name));
    if on {
        ui.painter().rect_filled(rect, 4.0, ui.visuals().selection.bg_fill);
        ui.painter().rect_stroke(rect, 4.0, Stroke::new(1.0, palette.accent.gamma_multiply(0.6)), StrokeKind::Inside);
    } else if r.hovered() {
        ui.painter().rect_filled(rect, 4.0, palette.hover_flat);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        g,
        FontId::new(13.0, egui::FontFamily::Name("icons".into())),
        if on { lit(palette) } else { palette.muted },
    );
    r.on_hover_text(tip).clicked()
}

/// The map search: a magnifier, the text, and a clear button when there is text.
fn search_box(ui: &mut Ui, text: &mut String) {
    let palette = crate::theme::pal();
    let icons = FontId::new(12.0, egui::FontFamily::Name("icons".into()));
    let w = ui.available_width().max(68.0);
    let frame = egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(ui.visuals().widgets.inactive.bg_stroke)
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(6, 2));
    frame.show(ui, |ui| {
        ui.set_width(w - 14.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(egui::RichText::new(glyph::SEARCH.to_string()).font(icons.clone()).color(palette.muted));
            let clear_w = if text.is_empty() { 0.0 } else { 20.0 };
            let field = ui.add(
                egui::TextEdit::singleline(text)
                    .frame(egui::Frame::NONE)
                    .hint_text("Search maps")
                    .desired_width((ui.available_width() - clear_w - 4.).max(22.0)),
            );
            field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search maps"));
            field.on_hover_text("Search names, IDs, folders, units or hex addresses. Use -word to exclude a match.\n16x12 matches a size. 0x1A2B or $1A2B finds maps containing that address.\nUse value, curve or table for shape and folder:name for a folder.\nid:text searches only the ID and name:text only the name.");
            if !text.is_empty() {
                let (rect, r) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear search"));
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph::CLEAR, FontId::new(9.0, egui::FontFamily::Name("icons".into())), if r.hovered() { palette.ink } else { palette.muted });
                if r.on_hover_text("Clear the search").clicked() {
                    text.clear();
                }
            }
        });
    });
}

/// Show the number of active filters on the button that opens the panel.
fn filter_button(ui: &mut Ui, f: &mut crate::maps_ui::filter::Filter) {
    let palette = crate::theme::pal();
    let n = f.count_on();
    let (rect, r) = ui.allocate_exact_size(Vec2::new(if n > 0 { 36.0 } else { 24.0 }, 24.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Filters"));
    if n > 0 {
        ui.painter().rect_filled(rect, 4.0, ui.visuals().selection.bg_fill);
        ui.painter().rect_stroke(rect, 4.0, Stroke::new(1.0, palette.accent.gamma_multiply(0.6)), StrokeKind::Inside);
    } else if r.hovered() {
        ui.painter().rect_filled(rect, 4.0, palette.hover_flat);
    }
    let icons = FontId::new(13.0, egui::FontFamily::Name("icons".into()));
    if n > 0 {
        ui.painter().text(Pos2::new(rect.left() + 12.0, rect.center().y), Align2::CENTER_CENTER, glyph::FILTER, icons, lit(palette));
        let badge = Pos2::new(rect.right() - 9.0, rect.center().y);
        ui.painter().circle_filled(badge, 7.0, lit(palette));
        ui.painter().text(badge, Align2::CENTER_CENTER, n.to_string(), FontId::proportional(10.0), ink_on(palette.on_accent, lit(palette)));
    } else {
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph::FILTER, icons, palette.muted);
    }
    let r = r.on_hover_text("Filter maps by content, changes, comments, shape, duplicates, review status or flag");
    egui::Popup::from_toggle_button_response(&r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_width(370.0);
        let height = (ui.ctx().content_rect().height() - 40.0).max(120.0);
        egui::ScrollArea::vertical().max_height(height).show(ui, |ui| filter_panel(ui, f));
    });
}

/// Each section allows one choice.
fn filter_panel(ui: &mut Ui, f: &mut crate::maps_ui::filter::Filter) {
    use crate::maps_ui::filter::{Changes, Checked, Comment, Content, Duplicates, Flagged, Op, ShapeFilter};
    fn section<T: PartialEq + Copy>(ui: &mut Ui, title: &str, value: &mut T, choices: &[(T, &str)]) {
        ui.label(egui::RichText::new(title).size(11.0).strong());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(2.0, 2.0);
            for (v, label) in choices {
                if ui.selectable_label(*value == *v, *label).clicked() {
                    *value = *v;
                }
            }
        });
        ui.add_space(4.0);
    }
    ui.horizontal(|ui| {
        ui.strong("Filter maps");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_enabled(!f.is_off(), egui::Button::new("Reset").small()).on_hover_text("Show every map again").clicked() {
                *f = crate::maps_ui::filter::Filter::default();
            }
        });
    });
    ui.separator();
    section(
        ui,
        "Content",
        &mut f.content,
        &[
            (Content::All, "All"),
            (Content::OnlyZero, "Only 0"),
            (Content::NotOnlyZero, "Not only 0"),
            (Content::AllIdentical, "All the same"),
            (Content::NotAllIdentical, "Not all the same"),
            (Content::AllMatch, "All values…"),
            (Content::SomeMatch, "Some values…"),
        ],
    );
    if matches!(f.content, Content::AllMatch | Content::SomeMatch) {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            egui::ComboBox::from_id_salt("map-filter-op").selected_text(f.op.label()).width(80.0).show_ui(ui, |ui| {
                for o in Op::ALL {
                    ui.selectable_value(&mut f.op, o, o.label());
                }
            });
            let a = ui.add(egui::TextEdit::singleline(&mut f.a).desired_width(64.0).hint_text("value"));
            a.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Compare with"));
            if f.op == Op::Between {
                ui.label("to");
                let b = ui.add(egui::TextEdit::singleline(&mut f.b).desired_width(64.0).hint_text("value"));
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Compare up to"));
            }
        });
        ui.weak("Shown values, through each map's factor.");
        ui.add_space(4.0);
    }
    section(
        ui,
        "Changes to cells or axes",
        &mut f.changes,
        &[
            (Changes::All, "All"),
            (Changes::Unsaved, "Unsaved"),
            (Changes::FromOriginal, "Changed from Original"),
            (Changes::OnlyChanged, "Changed from reference"),
            (Changes::OnlyUnchanged, "Unchanged from reference"),
        ],
    );
    section(ui, "Comments", &mut f.comment, &[(Comment::All, "All"), (Comment::With, "With a comment"), (Comment::Without, "Without")]);
    section(
        ui,
        "Shape",
        &mut f.shape,
        &[(ShapeFilter::All, "All"), (ShapeFilter::Values, "Values"), (ShapeFilter::Curves, "Curves"), (ShapeFilter::Tables, "Tables")],
    );
    section(
        ui,
        "Duplicates",
        &mut f.duplicates,
        &[(Duplicates::ShowAll, "Show all"), (Duplicates::Hide, "Hide"), (Duplicates::Only, "Only duplicates")],
    );
    section(
        ui,
        "Potential maps",
        &mut f.checked,
        &[(Checked::All, "All"), (Checked::Potential, "Only potential"), (Checked::Confirmed, "Hide potential")],
    );
    section(ui, "Flags", &mut f.flag, &[(Flagged::All, "All"), (Flagged::ToCheck, "To check only"), (Flagged::NotDone, "Not done")]);
}

/// Show each active filter as a removable chip under the toolbar.
fn filter_chips(ui: &mut Ui, f: &mut crate::maps_ui::filter::Filter, hidden: usize) {
    use crate::maps_ui::filter::{Changes, Checked, Comment, Content, Duplicates, Flagged, ShapeFilter};
    let palette = crate::theme::pal();
    if f.is_off() {
        return;
    }
    let mut chips: Vec<(String, u8)> = Vec::new();
    if f.content != Content::All {
        let mut t = f.content.label().trim_start_matches("Content: ").trim_end_matches(" …").to_string();
        if matches!(f.content, Content::AllMatch | Content::SomeMatch) && !f.a.trim().is_empty() {
            t = format!("{t} {} {}", f.op.label(), f.a.trim());
        }
        chips.push((t, 0));
    }
    if f.changes != Changes::All {
        chips.push((f.changes.label().trim_start_matches("Changes: ").to_string(), 1));
    }
    if f.comment != Comment::All {
        chips.push((f.comment.label().trim_start_matches("Comment: ").to_string(), 2));
    }
    if f.shape != ShapeFilter::All {
        chips.push((f.shape.label().trim_start_matches("Shape: ").to_string(), 3));
    }
    if f.duplicates != Duplicates::ShowAll {
        chips.push((f.duplicates.label().trim_start_matches("Duplicates: ").to_string(), 4));
    }
    if f.checked != Checked::All {
        chips.push((f.checked.label().trim_start_matches("Potential: ").to_string(), 5));
    }
    if f.flag != Flagged::All {
        chips.push((f.flag.label().trim_start_matches("Flags: ").to_string(), 6));
    }
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
        for (text, which) in chips {
            let label = format!("{text}  ✕");
            let r = ui.add(
                egui::Button::new(egui::RichText::new(label).size(11.0).color(ink_on(palette.accent, palette.select)))
                    .fill(ui.visuals().selection.bg_fill)
                    .corner_radius(9.0)
                    .small(),
            );
            if r.on_hover_text("Turn this filter off").clicked() {
                match which {
                    0 => f.content = Content::All,
                    1 => f.changes = Changes::All,
                    2 => f.comment = Comment::All,
                    3 => f.shape = ShapeFilter::All,
                    4 => f.duplicates = Duplicates::ShowAll,
                    5 => f.checked = Checked::All,
                    _ => f.flag = Flagged::All,
                }
            }
        }
        ui.label(egui::RichText::new(format!("{hidden} hidden")).size(11.0).color(palette.muted));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn editor_search_and_view_fit_one_line_at_minimum_width() {
        let controls = MapListControls {
            search: "Torque".into(),
            filters: Filter { content: Content::OnlyZero, ..Filter::default() },
            ..Default::default()
        };
        let mut h = Harness::builder().with_size([640.0, 420.0]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, state: &mut MapListControls| {
                ui.set_width(168.0);
                state.show_editor(ui, &MapFilterCache::default(), &mut MapPreferences::default(), Vec::new);
            },
            controls,
        );
        h.run();
        let search = h.get_by_label("Search maps").rect();
        for label in ["Filters", "Map sources", "Map view"] {
            let button = h.get_by_label(label).rect();
            assert!(button.y_range().contains(search.center().y) && button.right() <= 180.0, "{label} at {button:?}");
        }
        assert!(h.query_by_label("Protect advanced maps").is_none());
        h.get_by_label("Map view").click();
        h.run();
        h.get_by_label("Protect advanced maps");
        h.get_by_label("Show IDs").click();
        h.run();
        assert!(h.state().show_ids);
        assert_eq!(h.state().search, "Torque");
    }

    #[test]
    fn minimum_width_keeps_search_and_all_four_actions_visible() {
        let controls = MapListControls {
            search: "Torque".into(),
            filters: Filter { content: Content::OnlyZero, ..Filter::default() },
            ..Default::default()
        };
        let mut h = Harness::builder().with_size([640.0, 420.0]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, state: &mut MapListControls| {
                ui.set_width(168.0); // 180-point sidebar minus both margins.
                state.show(ui, 2, "This project");
            },
            controls,
        );
        h.run();
        let search = h.get_by_label("Search maps").rect();
        for label in ["Filters", "View by folders", "View by item type", "Show IDs"] {
            let button = h.get_by_label(label).rect();
            assert!(button.top() >= search.bottom() && button.right() <= 180.0, "{label} at {button:?}");
        }
        h.get_by_label("Filters").click();
        h.run();
        h.get_by_label("Only potential").click();
        h.run();
        assert_eq!(h.state().filters.checked, crate::maps_ui::filter::Checked::Potential);
        assert_eq!(h.state().search, "Torque");
    }

    #[test]
    fn what_is_switched_on_reads_on_its_fill_in_every_theme() {
        use crate::selection_look::contrast;
        use eframe::egui::{FontFamily, Shape};
        for kind in crate::theme::ThemeKind::ALL {
            let controls = MapListControls {
                show_ids: true,
                filters: Filter { content: Content::OnlyZero, ..Filter::default() },
                ..Default::default()
            };
            let mut h = Harness::builder().with_size([640.0, 420.0]).with_context_setup(crate::theme::apply).build_ui_state(
                |ui, state: &mut MapListControls| {
                    state.show(ui, 2, "This project");
                },
                controls,
            );
            crate::theme::apply_look(&h.ctx, kind, crate::theme::BODY_SIZE);
            h.run();
            let fill = crate::theme::pal().select;
            let shapes = &h.output().shapes;
            let lit: Vec<Rect> = shapes
                .iter()
                .filter_map(|s| if let Shape::Rect(r) = &s.shape { (r.fill == fill).then_some(r.rect) } else { None })
                .collect();
            assert!(lit.len() >= 3, "{kind:?}: the filter button, the IDs button and the chip: {lit:?}");
            for (i, s) in shapes.iter().enumerate() {
                let (at, ink, least) = match &s.shape {
                    Shape::Text(t) => {
                        let format = &t.galley.job.sections[0].format;
                        let icon = format.font_id.family == FontFamily::Name("icons".into());
                        let ink = if format.color == Color32::PLACEHOLDER { t.fallback_color } else { format.color };
                        (t.visual_bounding_rect().center(), t.override_text_color.unwrap_or(ink), if icon { 2.0 } else { 4.0 })
                    }
                    Shape::Circle(c) => (c.center, c.fill, 2.0),
                    _ => continue,
                };
                if lit.iter().any(|r| r.contains(at)) {
                    // The number of filters stands on a disc.
                    let disc = shapes[..i].iter().rev().find_map(|s| match &s.shape {
                        Shape::Circle(c) if c.center.distance(at) < 3.0 => Some(c.fill),
                        _ => None,
                    });
                    let ratio = contrast(ink, disc.unwrap_or(fill));
                    assert!(ratio >= least, "{kind:?}: {ink:?} has a contrast of {ratio}");
                }
            }
        }
    }
}
