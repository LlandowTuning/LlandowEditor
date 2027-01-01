use super::*;
use le_ui::dialog;

mod open_dialogs;

impl MapsUi {
    /// The map list, as a panel on the left. Call before the central panel.
    pub fn list_panel(
        &mut self,
        ui: &mut Ui,
        project: Option<&mut Project>,
        grid: &mut HexGrid,
        prefs: &mut MapPreferences,
        notices: impl FnOnce(&mut Ui),
    ) {
        self.sync_bands(project.as_deref(), grid);
        // F / Shift+F in the hex view went to a potential map: select it here.
        if let (Some((p, m)), Some(project)) = (grid.picked_potential.take(), project.as_deref()) {
            self.pick(project, &p, &m);
        }
        if let Some(project) = project.as_deref()
            && (self.show_list || self.summary_open)
        {
            self.prepare_editor_list(project, grid, prefs);
        }
        // Maps live in projects: a plain file (or the benchmark) gets no panel.
        if !self.show_list || project.is_none() {
            return;
        }
        let writable = project.as_deref().is_some_and(Project::is_writable);
        let face = ui.visuals().panel_fill;
        egui::Panel::left("maps")
            .resizable(true)
            .default_size(290.0)
            .min_size(180.0)
            .frame(egui::Frame::new().fill(face).inner_margin(egui::Margin::symmetric(6, 6)))
            .show(ui, |ui| {
                let mut actions: Vec<ListAction> = Vec::new();
                let Some(project) = project else { return };
                self.list_header(ui, project, prefs, notices, &mut actions);
                ui.add_space(4.0);
                self.list_rows(ui, project, grid, prefs, writable, &mut actions);
                for action in actions {
                    self.list_action_with_prefs(action, project, grid, Some(prefs));
                }
                if self.bands_for.is_none() {
                    self.sync_bands(Some(project), grid);
                }
                // Enter on the picked map opens it, when nothing else has the keys.
                if self.focus.is_none()
                    && !ui.ctx().text_edit_focused()
                    && ui.input(|i| i.key_pressed(Key::Enter))
                    && ui.ui_contains_pointer()
                    && let Some((p, m)) = self.picked.clone()
                {
                    self.open_window(&p, &m);
                }
                self.list_flag_keys(ui.ctx(), project);
            });
    }

    /// Keep the tree controls out of the way until this memory has maps.
    fn list_header(
        &mut self,
        ui: &mut Ui,
        project: &Project,
        prefs: &mut MapPreferences,
        notices: impl FnOnce(&mut Ui),
        actions: &mut Vec<ListAction>,
    ) {
        let writable = project.is_writable();
        let has_maps = self.hidden_cache.has_maps;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(4.0);
            let (mark, _) = ui.allocate_exact_size(egui::vec2(18., 20.), egui::Sense::hover());
            crate::kit::glyph(ui, mark.center(), crate::chrome::icon::MAP, 16., crate::theme::pal().accent);
            ui.add_space(2.);
            ui.label(egui::RichText::new("Maps").font(crate::chrome::semibold(15.)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::kit::icon_button(ui, crate::chrome::icon::SETTINGS, "Open map manager", true, false)
                    .on_hover_text("Open map manager")
                    .clicked()
                {
                    self.open_manager(None, None);
                }
                if writable {
                    let add = crate::kit::icon_button(ui, glyph::ADD, "Add to maps", true, false)
                        .on_hover_text("Define a map, create a pack or add a folder");
                    egui::Popup::menu(&add).show(|ui| {
                        let hint = crate::chrome::key_hints(ui);
                        for (icon, name, action) in [
                            (glyph::TABLE, hint(crate::keymap::Action::DefineMap, "Define map"), ListAction::Define),
                            (glyph::PACK, "New map set".into(), ListAction::NewPack),
                            (glyph::NEW_FOLDER, "Add folder".into(), ListAction::NewFolderHere),
                        ] {
                            if crate::kit::small_command(ui, icon, &name).clicked() {
                                actions.push(action);
                                ui.close();
                            }
                        }
                    });
                    // The empty list offers detection as a labelled button below.
                    if has_maps
                        && self.detect_name.is_some()
                        && crate::kit::icon_button(ui, glyph::DETECT, "Find maps", true, false).on_hover_text(DETECT_TIP).clicked()
                    {
                        self.requests.request(MapsRequest::Detect);
                    }
                }
            });
        });
        notices(ui);
        if has_maps || project.has_diagnostic_reports() || !self.controls.hidden_sources.is_empty() {
            let ids = self.controls.show_ids;
            let changed = self.controls.show_editor(ui, &self.hidden_cache, prefs, || {
                let diagnostic = self.row_cache.as_ref().and_then(|cache| cache.diagnostic_source.as_ref());
                map_tree::sources(project, &self.map_providers, diagnostic)
            });
            if changed {
                self.bands_for = None;
                if self.controls.hidden_sources.contains(map_tree::PROJECT) {
                    self.batch.clear_selection();
                    self.renaming = None;
                }
                if self
                    .picked
                    .as_ref()
                    .and_then(|(id, _)| project.pack(id))
                    .is_some_and(|p| !map_tree::visible(p, &self.map_providers, &self.controls.hidden_sources))
                {
                    self.picked = None;
                }
            }
            if ids != self.controls.show_ids {
                self.generation += 1;
            }
            self.hidden_cache.flags.count_line(ui, project, &mut self.controls.filters.flag);
        } else {
            ui.separator();
        }
    }

    fn list_rows(
        &mut self,
        ui: &mut Ui,
        project: &Project,
        grid: &HexGrid,
        prefs: &mut MapPreferences,
        writable: bool,
        actions: &mut Vec<ListAction>,
    ) {
        let packs: Vec<(&Pack, bool)> = project.pack_list().collect();
        self.batch.toolbar(ui, project);
        self.selection_tools.toolbar(ui, project, grid, self.batch.keys(), &packs);
        let default_id = default_pack(project).map(|p| p.pack_id.as_str());
        let has_maps = self.hidden_cache.has_maps;
        let address_width = address_width(ui, grid);
        self.open_map_dialogs(ui, project, address_width);
        if !writable {
            self.renaming = None;
        }
        let previous_hidden = self.hidden_cache.hidden.len();
        self.hidden_cache.refresh(&self.controls.filters, project, Some(&project.versions().working_base_version_id), 0, grid, &packs);
        if previous_hidden != self.hidden_cache.hidden.len() {
            ui.ctx().request_repaint(); // refresh the filter badge above the list
        }
        let rows = self.editor_rows(project, grid, &packs);
        if has_maps
            && self.controls.personal_view != favourites::View::All
            && !rows.iter().any(|r| matches!(r, list::Row::Section { count: 1.., .. } | list::Row::Pack { count: 1.., .. }))
        {
            ui.weak(if self.controls.personal_view == favourites::View::Favourites {
                "No matching favourites. Right-click a map in All to pin it."
            } else {
                "No matching maps in Simple view. Choose All to include advanced maps."
            });
        }
        let list = ListContext { project, packs: &packs, rows: &rows, default_id, writable, address_width };
        // show_rows measures the spacing before it computes the visible range.
        // The virtual row stride and the height actually painted must agree.
        let spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut tree = egui::ScrollArea::vertical().auto_shrink([false, !has_maps]);
        if !has_maps {
            // Leave space for the empty actions even with many empty folders.
            tree = tree.max_height(ui.available_height() * 0.5);
        }
        tree.show_rows(ui, LIST_ROW_H, rows.len(), |ui, range| {
            for index in range {
                match &rows[index] {
                    list::Row::Section { key, title, count } => {
                        let local = key == map_tree::PROJECT;
                        if local && self.controls.hidden_sources.contains(key) {
                            let out = tree_row(
                                ui,
                                false,
                                LIST_ROW_H,
                                0,
                                None,
                                glyph::PACK,
                                title,
                                "Off",
                                false,
                                true,
                                None,
                                None,
                                RowKind::DefaultPack,
                            );
                            if out.row.on_hover_text("Show project maps").clicked() {
                                self.show_project_maps();
                                ui.ctx().request_repaint();
                            }
                            continue;
                        }
                        if local && let Some(pi) = packs.iter().position(|(pack, _)| default_id == Some(pack.pack_id.as_str())) {
                            self.pack_row(ui, &list, pi, true, *count, actions);
                            continue;
                        }
                        let open = !self.folded.contains(key);
                        let empty = local && !packs.iter().any(|(p, _)| !p.is_source());
                        let out = tree_row(
                            ui,
                            false,
                            LIST_ROW_H,
                            0,
                            (!empty).then_some(open),
                            glyph::PACK,
                            title,
                            &count.to_string(),
                            false,
                            false,
                            None,
                            None,
                            if local { RowKind::DefaultPack } else { RowKind::SourcePack },
                        );
                        if empty && out.row.clicked() {
                            actions.push(ListAction::Manage(String::new()));
                        } else if out.chevron || out.row.clicked() {
                            actions.push(ListAction::Fold(key.clone()));
                        }
                        if local {
                            out.row.on_hover_text("Your editable maps and map sets").context_menu(|ui| {
                                if writable {
                                    if ui.button("New map set").clicked() {
                                        actions.push(ListAction::NewPack);
                                    }
                                    if ui.button("Define map").clicked() {
                                        actions.push(ListAction::Define);
                                    }
                                }
                                if ui.button("Manage…").clicked() {
                                    actions.push(ListAction::Manage(String::new()));
                                }
                            });
                        }
                    }
                    list::Row::Diagnostics { depth } => {
                        let out = tree_row(
                            ui,
                            false,
                            LIST_ROW_H,
                            *depth,
                            None,
                            glyph::TABLE,
                            "Saved DTC table",
                            "",
                            false,
                            false,
                            None,
                            None,
                            RowKind::Heading,
                        );
                        if out.row.on_hover_text("Open the saved diagnostic trouble codes for this image.").clicked() {
                            self.requests.request(MapsRequest::SavedDtc);
                        }
                    }
                    crate::maps_ui::list::Row::Pack { pi, enabled, count } => self.pack_row(ui, &list, *pi, *enabled, *count, actions),
                    crate::maps_ui::list::Row::Group { pi, kind, count } => {
                        let key = kind.fold_key(&packs[*pi].0.pack_id);
                        let open = !self.folded.contains(&key);
                        let label = kind.label();
                        let count = count.to_string();
                        let icon = group_icon(*kind);
                        let out = tree_row(
                            ui,
                            false,
                            LIST_ROW_H,
                            1 + if default_id == Some(packs[*pi].0.pack_id.as_str()) {
                                0
                            } else {
                                map_tree::pack_depth(packs[*pi].0, &self.map_providers)
                            },
                            Some(open),
                            icon,
                            label,
                            &count,
                            false,
                            false,
                            None,
                            None,
                            RowKind::Heading,
                        );
                        if out.chevron || out.row.double_clicked() {
                            actions.push(ListAction::Fold(key));
                        }
                    }
                    crate::maps_ui::list::Row::Folder { pi, path, depth, count } => {
                        self.folder_row(ui, &list, *pi, path, *depth, *count, actions)
                    }
                    crate::maps_ui::list::Row::Map { pi, mi, enabled, depth } => {
                        self.map_row(ui, &list, grid, prefs, (*pi, *mi), *enabled, *depth, actions)
                    }
                }
            }
        });
        ui.spacing_mut().item_spacing.y = spacing;
        if !has_maps {
            self.empty_hint(ui, writable, actions);
        }
    }

    fn empty_hint(&mut self, ui: &mut Ui, writable: bool, actions: &mut Vec<ListAction>) {
        ui.add_space(12.);
        ui.vertical_centered(|ui| {
            if !writable {
                ui.weak("No maps in this read-only project.");
                return;
            }
            // The usual first steps, most common first.
            ui.weak("No maps yet");
            ui.add_space(6.);
            ui.spacing_mut().item_spacing.y = 6.;
            if self.detect_name.is_some()
                && crate::kit::command(ui, crate::chrome::icon::FIND_MAPS, "Find maps", true, true).on_hover_text(DETECT_TIP).clicked()
            {
                self.requests.request(MapsRequest::Detect);
            }
            if crate::kit::command(ui, crate::chrome::icon::OPEN, "Import map list…", false, true)
                .on_hover_text("Read LTDef directly or choose an available converter for other map lists.")
                .clicked()
            {
                self.requests.request(MapsRequest::Import);
            }
            let define = crate::chrome::key_hints(ui)(crate::keymap::Action::DefineMap, "Define map");
            if crate::kit::command(ui, crate::chrome::icon::ADD, &define, false, true)
                .on_hover_text("Define a map by hand at the cursor or from the selected cells.")
                .clicked()
            {
                actions.push(ListAction::Define);
            }
            ui.add_space(4.);
            ui.add(
                egui::Label::new(egui::RichText::new("Found maps start as potential maps until you confirm them.").weak().small()).wrap(),
            );
        });
        ui.add_space(12.);
    }

    /// A pack's row: fold, tick box, rename, drag and drop, and its menu.
    fn pack_row(&mut self, ui: &mut Ui, list: &ListContext, pi: usize, enabled: bool, count: usize, actions: &mut Vec<ListAction>) {
        let pack = list.packs[pi].0;
        let is_default = list.default_id == Some(pack.pack_id.as_str());
        let fold_key = if is_default { map_tree::PROJECT } else { &pack.pack_id };
        let open = !self.folded.contains(fold_key);
        let target = RenameTarget::Pack(pack.pack_id.clone());
        let waiting = pack.potential_count();
        let name = if is_default { DEFAULT_PACK_NAME.to_owned() } else { map_tree::label(pack, &self.map_providers) };
        let depth = if is_default { 0 } else { map_tree::pack_depth(pack, &self.map_providers) };
        let kind = if is_default {
            RowKind::DefaultPack
        } else if pack.is_source() && depth > 0 {
            RowKind::SourceChild
        } else if pack.is_source() {
            RowKind::SourcePack
        } else {
            RowKind::Heading
        };
        let renaming = self.renaming.as_mut().filter(|r| !pack.is_source() && r.target == target);
        let count = count.to_string();
        let out = tree_row(
            ui,
            list.writable,
            LIST_ROW_H,
            depth,
            Some(open),
            glyph::PACK,
            &name,
            &count,
            false,
            !enabled,
            (!is_default).then_some(enabled),
            renaming,
            kind,
        );
        if out.chevron || (is_default && out.row.clicked()) || (!is_default && out.row.double_clicked()) {
            actions.push(ListAction::Fold(fold_key.to_owned()));
        }
        if out.check {
            actions.push(ListAction::Toggle(pack.pack_id.clone(), !enabled));
        }
        if let Some(done) = out.rename_done {
            actions.push(if done { ListAction::CommitRename } else { ListAction::CancelRename });
        }
        if list.writable && !pack.is_source() {
            if !is_default {
                out.row.dnd_set_drag_payload(DragPack(pack.pack_id.clone()));
            }
            if let Some(d) = out.row.dnd_release_payload::<DragMap>() {
                actions.push(drop_map(ui, &d, &pack.pack_id, ""));
            }
            if !is_default
                && let Some(d) = out.row.dnd_release_payload::<DragPack>()
                && d.0 != pack.pack_id
            {
                actions.push(ListAction::MovePack(d.0.clone(), pi));
            }
        }
        let hover = format!(
            "{}  ·  {}  ·  {} maps{}{}",
            name,
            pack.origin.label(),
            pack.maps.len(),
            if pack.is_source() && list.writable {
                "\nUse Map properties to edit a definition and save it in your own map set.".to_owned()
            } else if list.writable && waiting > 0 {
                format!("\n{waiting} potential maps to check. Right-click a map to confirm or dismiss it.")
            } else {
                String::new()
            },
            if pack.dismissed.is_empty() {
                String::new()
            } else if pack.is_source() && list.writable {
                format!("\n{} hidden. Right-click this pack to restore maps.", pack.dismissed.len())
            } else if pack.is_source() {
                format!("\n{} hidden", pack.dismissed.len())
            } else {
                format!("\n{} dismissed", pack.dismissed.len())
            },
        );
        out.row.on_hover_text(hover).context_menu(|ui| {
            if list.writable && pack.is_source() {
                if !pack.maps.is_empty() && ui.button("Copy to…").clicked() {
                    self.copy_to(list.project, &pack.pack_id, None);
                }
                if pack.origin == Origin::Scan && pack.owner.is_some() && ui.button("Resync from provider").clicked() {
                    self.requests.request(MapsRequest::Resync(pack.owner.clone().unwrap_or_default()));
                }
            }
            pack_menu(ui, list, pi, enabled, actions);
            self.close_windows_menu(ui);
        });
    }

    /// A folder's row: fold, rename, a drop target for maps, and its menu.
    #[allow(clippy::too_many_arguments)]
    fn folder_row(
        &mut self,
        ui: &mut Ui,
        list: &ListContext,
        pi: usize,
        path: &str,
        depth: usize,
        count: usize,
        actions: &mut Vec<ListAction>,
    ) {
        let pack = list.packs[pi].0;
        let key = crate::maps_ui::list::folder_key(&pack.pack_id, path);
        let open = !self.folded.contains(&key);
        let target = RenameTarget::Folder(pack.pack_id.clone(), path.to_string());
        let icon = if open { glyph::FOLDER_OPEN } else { glyph::FOLDER };
        let renaming = self.renaming.as_mut().filter(|r| !pack.is_source() && r.target == target);
        let (leaf, count) = (crate::maps_ui::list::leaf(path), count.to_string());
        let out = tree_row(
            ui,
            list.writable && !pack.is_source(),
            LIST_ROW_H,
            depth,
            Some(open),
            icon,
            leaf,
            &count,
            false,
            false,
            None,
            renaming,
            RowKind::Heading,
        );
        if out.chevron || out.row.double_clicked() {
            actions.push(ListAction::Fold(key));
        }
        if let Some(done) = out.rename_done {
            actions.push(if done { ListAction::CommitRename } else { ListAction::CancelRename });
        }
        if !list.writable || pack.is_source() {
            return;
        }
        if let Some(d) = out.row.dnd_release_payload::<DragMap>() {
            actions.push(drop_map(ui, &d, &pack.pack_id, path));
        }
        let (id, path) = (pack.pack_id.clone(), path.to_string());
        out.row.context_menu(|ui| {
            if ui.button("New folder").clicked() {
                actions.push(ListAction::NewFolder(id.clone(), path.clone()));
            }
            if ui.button("Rename").clicked() {
                actions.push(ListAction::StartRename(
                    RenameTarget::Folder(id.clone(), path.clone()),
                    crate::maps_ui::list::leaf(&path).to_string(),
                ));
            }
            ui.separator();
            if ui.button("Delete folder").on_hover_text("Its maps move up a level").clicked() {
                actions.push(ListAction::DeleteFolder(id.clone(), path.clone()));
            }
            self.close_windows_menu(ui);
        });
    }

    fn close_windows_menu(&mut self, ui: &mut Ui) {
        if self.windows.iter().any(|w| w.open) || !self.sibling_dialogs.is_empty() {
            ui.separator();
            if open_dialogs::close_all_item(ui) {
                self.close_all_map_windows(ui.ctx());
            }
        }
    }

    /// A map's row: its marks, click, double-click, drag, tooltip and menu.
    #[allow(clippy::too_many_arguments)]
    fn map_row(
        &mut self,
        ui: &mut Ui,
        list: &ListContext,
        grid: &HexGrid,
        prefs: &mut MapPreferences,
        key: crate::maps_ui::list::MapIndex,
        enabled: bool,
        depth: usize,
        actions: &mut Vec<ListAction>,
    ) {
        let (pi, mi) = key;
        let (pack, map) = (list.packs[pi].0, &list.packs[pi].0.maps[mi]);
        let writable = list.writable && !pack.is_source();
        let picked = self.picked.as_ref().is_some_and(|(p, m)| *p == pack.pack_id && *m == map.map_id);
        let icon = map_icon(map.shape());
        let name = label_of(map, self.controls.show_ids);
        let right = map.size_text();
        let address = format!("{:X}", map.address);
        let marks = self.marks(key, pack, grid, list.project.pack_generation());
        let selected = self.batch.selected(key, picked);
        let row_kind = RowKind::Map { address: &address, width: list.address_width };
        let out = tree_row(ui, writable, LIST_ROW_H, depth, None, icon, &name, &right, selected, !enabled, None, None, row_kind);
        let mut close = marks.any() && mark_row(ui, &out.row, out.right_x, marks, &name, &grid.colours);
        let r = out.row;
        if picked && std::mem::take(&mut self.scroll_to_pick) {
            r.scroll_to_me(Some(egui::Align::Center));
        }
        if writable {
            r.dnd_set_drag_payload(DragMap { pack_id: pack.pack_id.clone(), map_id: map.map_id.clone() });
        }
        if r.clicked() && !self.batch.click(ui, key, list.rows, writable && enabled) {
            actions.push(ListAction::Pick(pack.pack_id.clone(), map.map_id.clone()));
        }
        if r.double_clicked() {
            actions.push(ListAction::Open(pack.pack_id.clone(), map.map_id.clone()));
        }
        let r = r.on_hover_text(format!(
            "{}{}{}\n{} {} at {:X}  {}{}\nClick: select it in the hex view.  Double-click or Enter: open it.{}",
            if pack.is_source() && list.writable {
                "Right-click to hide this map or edit it in Map properties.\n"
            } else if map.potential && writable {
                "Potential map. Right-click to confirm or dismiss it.\n"
            } else {
                ""
            },
            map.name,
            if map.symbol.is_empty() { String::new() } else { format!("  ({})", map.symbol) },
            map.size_text(),
            map.storage.label(),
            map.address,
            map.unit,
            if map.description.is_empty() { String::new() } else { format!("\n{}", map.description) },
            if writable {
                "\nCtrl+click to select several maps or Shift+click for a range.\nDrag onto a pack or folder to move it. Hold Ctrl as you drop to copy it."
            } else {
                ""
            },
        ));
        r.context_menu(|ui| {
            if ui.button("Open").clicked() {
                actions.push(ListAction::Open(pack.pack_id.clone(), map.map_id.clone()));
            }
            self.side_by_side.menu(ui, key, self.batch.keys(), list.packs);
            if marks.open && ui.button("Close map window").clicked() {
                close = true;
                ui.close();
            }
            if pack.is_source() {
                if list.writable && ui.button("Hide map").on_hover_text(HIDE_MAP_TIP).clicked() {
                    actions.push(ListAction::Dismiss(pack.pack_id.clone(), vec![map.map_id.clone()]));
                }
                if ui.button("Map properties…").clicked() {
                    actions.push(ListAction::Props(pack.pack_id.clone(), map.map_id.clone()));
                }
            }
            values_item(ui, list, self.batch.keys(), key, actions);
            self.close_windows_menu(ui);
            self.hidden_cache.personal.menu(ui, prefs, key, pack);
            if let Some(problem) = self.hidden_cache.flags.menu(ui, list.project, key, self.batch.keys(), list.packs) {
                self.problem = Some(problem);
            }
            if enabled && !pack.is_source() {
                self.batch.menu(ui, key, list.rows, list.project, grid);
            }
            self.selection_tools.menu(ui, key, self.batch.keys(), list.project, writable && enabled);
            if writable {
                map_menu(ui, list, pack, map, actions);
            }
        });
        if close && let Some(window) = self.windows.iter_mut().find(|w| w.pack_id == pack.pack_id && w.map_id == map.map_id) {
            window.open = false;
        }
    }
}

/// What the rows of one frame of the list share.
struct ListContext<'a> {
    project: &'a Project,
    packs: &'a [(&'a Pack, bool)],
    rows: &'a [crate::maps_ui::list::Row],
    default_id: Option<&'a str>,
    writable: bool,
    address_width: f32,
}

/// Restore a map even when its pack has no visible definitions left.
pub(super) fn hidden_maps_menu(ui: &mut Ui, pack: &Pack, actions: &mut Vec<ListAction>) {
    if pack.dismissed.is_empty() {
        return;
    }
    let title = if pack.is_source() { "Hidden maps" } else { "Dismissed maps" };
    ui.menu_button(format!("{title} ({})", pack.dismissed.len()), |ui| {
        if ui.button("Restore all").clicked() {
            actions.push(ListAction::Restore(pack.pack_id.clone(), pack.dismissed.iter().map(|d| d.map.map_id.clone()).collect()));
            ui.close();
        }
        ui.separator();
        ui.set_width(280.);
        let height = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical().max_height(240.).show_rows(ui, height, pack.dismissed.len(), |ui, rows| {
            for d in &pack.dismissed[rows] {
                let text = format!("{:X}  {}  {}", d.map.address, d.map.size_text(), d.map.name);
                if ui.add(egui::Button::new(&text).truncate()).on_hover_text(format!("Restore {text}")).clicked() {
                    actions.push(ListAction::Restore(pack.pack_id.clone(), vec![d.map.map_id.clone()]));
                    ui.close();
                }
            }
        });
    });
}

/// A pack's context menu.
fn pack_menu(ui: &mut Ui, list: &ListContext, pi: usize, enabled: bool, actions: &mut Vec<ListAction>) {
    let (packs, writable) = (list.packs, list.writable);
    let pack = packs[pi].0;
    let id = pack.pack_id.clone();
    let (place, last) = (pi, packs.len() - 1);
    if writable && !pack.is_source() {
        let root = list.default_id == Some(id.as_str());
        if root && ui.button("New map set").clicked() {
            actions.push(ListAction::NewPack);
        }
        if ui.button("New folder").clicked() {
            actions.push(ListAction::NewFolder(id.clone(), String::new()));
        }
        if !root && ui.button("Rename").clicked() {
            actions.push(ListAction::StartRename(RenameTarget::Pack(id.clone()), pack.name.clone()));
        }
        if ui.button("Duplicate").clicked() {
            actions.push(ListAction::DuplicatePack(id.clone()));
        }
    }
    if ui.button("Manage…").on_hover_text("Open the pack in the Map manager: its file, languages and definitions").clicked() {
        actions.push(ListAction::Manage(id.clone()));
    }
    let export_tip = "Save the pack as a definition file (.ltdef) for this file, to keep or to import into another project";
    if ui.button("Export definition…").on_hover_text(export_tip).clicked() {
        actions.push(ListAction::Export(id.clone(), false));
    }
    if ui.button("Export as CSV…").on_hover_text("One line per map, ;-separated, for Excel").clicked() {
        actions.push(ListAction::Export(id.clone(), true));
    }
    // The map list files this pack was imported from, kept as they were.
    let kept: Vec<_> = list
        .project
        .attachments()
        .unwrap_or_default()
        .into_iter()
        .filter(|a| a.is_map_list() && a.pack_id.as_deref() == Some(id.as_str()))
        .collect();
    if !kept.is_empty() {
        ui.menu_button("Export imported file", |ui| {
            for a in kept {
                let tip = format!("As imported {}", a.added_at.replace('T', " ").trim_end_matches('Z'));
                if ui.button(&a.file_name).on_hover_text(tip).clicked() {
                    actions.push(ListAction::ExportKept(a));
                }
            }
        });
    }
    if let Some(command) = crate::maps_ui::selection_tools::pack_menu(ui, pack, writable && !pack.is_source()) {
        actions.push(ListAction::Labels(id.clone(), command));
    }
    // The project header represents every personal set. Per-pack removal,
    // visibility and reordering apply to individual sets in the manager.
    if !writable || list.default_id == Some(id.as_str()) {
        return;
    }
    if ui.button(if enabled { "Switch off" } else { "Switch on" }).clicked() {
        actions.push(ListAction::Toggle(id.clone(), !enabled));
    }
    hidden_maps_menu(ui, pack, actions);
    if pack.is_source() {
        ui.separator();
        if ui.button("Delete pack…").clicked() {
            actions.push(ListAction::DeletePack(id));
        }
        return;
    }
    let potential_ids: Vec<String> = pack.maps.iter().filter(|m| m.potential).map(|m| m.map_id.clone()).collect();
    ui.add_enabled_ui(packs.iter().any(|(p, _)| p.pack_id != id && !p.is_source()), |ui| {
        ui.menu_button("Merge into", |ui| {
            for (other, _) in packs.iter().filter(|(o, _)| o.pack_id != id && !o.is_source()) {
                if ui.button(&other.name).clicked() {
                    actions.push(ListAction::Merge(id.clone(), other.pack_id.clone()));
                }
            }
        });
    });
    if !potential_ids.is_empty() {
        ui.separator();
        let n = potential_ids.len();
        let confirm_tip = "Mark them checked: normal colours, and a detector's re-run never removes them";
        if ui.button(format!("Confirm all {n} potential maps")).on_hover_text(confirm_tip).clicked() {
            actions.push(ListAction::Confirm(id.clone(), potential_ids.clone()));
        }
        let dismiss_tip = "Take them out; a detector's re-run will not propose them again. You can bring them back from Dismissed maps.";
        if ui.button(format!("Dismiss all {n} potential maps")).on_hover_text(dismiss_tip).clicked() {
            actions.push(ListAction::Dismiss(id.clone(), potential_ids.clone()));
        }
    }
    ui.separator();
    if ui.add_enabled(place > 0, egui::Button::new("Move up")).clicked() {
        actions.push(ListAction::MovePack(id.clone(), place - 1));
    }
    if ui.add_enabled(place < last, egui::Button::new("Move down")).clicked() {
        actions.push(ListAction::MovePack(id.clone(), place + 1));
    }
    ui.separator();
    if ui.button("Delete pack…").clicked() {
        actions.push(ListAction::DeletePack(id.clone()));
    }
}

/// The editing part of a map's context menu (a writable project only).
/// A row's export: the selected maps when the row is one of several, else
/// this map.
fn values_item(
    ui: &mut Ui,
    list: &ListContext,
    selected: &std::collections::BTreeSet<crate::maps_ui::list::MapIndex>,
    key: crate::maps_ui::list::MapIndex,
    actions: &mut Vec<ListAction>,
) {
    let several = selected.len() > 1 && selected.contains(&key);
    let label = if several { format!("Export {} maps' values as CSV…", selected.len()) } else { "Export values as CSV…".to_string() };
    let tip = "The axis values and the cells as each map's definition shows them, for a spreadsheet";
    if ui.button(label).on_hover_text(tip).clicked() {
        let id = |&(pi, mi): &crate::maps_ui::list::MapIndex| {
            let pack = list.packs[pi].0;
            (pack.pack_id.clone(), pack.maps[mi].map_id.clone())
        };
        actions.push(ListAction::ExportValues(if several { selected.iter().map(id).collect() } else { vec![id(&key)] }));
    }
}

fn map_menu(ui: &mut Ui, list: &ListContext, pack: &Pack, map: &MapDef, actions: &mut Vec<ListAction>) {
    let (pid, mid) = (pack.pack_id.clone(), map.map_id.clone());
    if map.potential {
        if ui.button("Confirm").on_hover_text("This is a map: mark it checked").clicked() {
            actions.push(ListAction::Confirm(pid.clone(), vec![mid.clone()]));
        }
        let dismiss_tip = "Not a map: take it out, and a detector's re-run will not propose it again";
        if ui.button("Dismiss").on_hover_text(dismiss_tip).clicked() {
            actions.push(ListAction::Dismiss(pid.clone(), vec![mid.clone()]));
        }
        ui.separator();
    }
    let indented = |f: &str| format!("{}{}", "    ".repeat(f.matches('/').count() + 1), crate::maps_ui::list::leaf(f));
    ui.menu_button("Move to", |ui| {
        for (other, _) in list.packs.iter().filter(|(p, _)| !p.is_source()) {
            let here = other.pack_id == pid && map.folder.trim_matches('/').is_empty();
            if ui.add_enabled(!here, egui::Button::new(&other.name)).clicked() {
                actions.push(ListAction::Move { from: pid.clone(), map: mid.clone(), to: other.pack_id.clone(), folder: String::new() });
            }
            for f in crate::maps_ui::list::all_folders(other) {
                let here = other.pack_id == pid && map.folder.trim_matches('/') == f;
                if ui.add_enabled(!here, egui::Button::new(indented(&f))).clicked() {
                    actions.push(ListAction::Move { from: pid.clone(), map: mid.clone(), to: other.pack_id.clone(), folder: f.clone() });
                }
            }
        }
    });
    ui.menu_button("Copy to", |ui| {
        for (other, _) in list.packs.iter().filter(|(p, _)| !p.is_source()) {
            if ui.button(&other.name).clicked() {
                actions.push(ListAction::Copy { from: pid.clone(), map: mid.clone(), to: other.pack_id.clone(), folder: String::new() });
            }
            for f in crate::maps_ui::list::all_folders(other) {
                if ui.button(indented(&f)).clicked() {
                    actions.push(ListAction::Copy { from: pid.clone(), map: mid.clone(), to: other.pack_id.clone(), folder: f.clone() });
                }
            }
        }
    });
    if ui.button("Duplicate").clicked() {
        actions.push(ListAction::DuplicateMap(pid.clone(), mid.clone()));
    }
    if ui.button("Copy to next address").on_hover_text("A new map with the same layout, starting right after this one").clicked() {
        actions.push(ListAction::CopyNext(pid.clone(), mid.clone()));
    }
    if ui.button("Create several maps…").on_hover_text("More maps with the same layout at regular distances, named with a number").clicked()
    {
        actions.push(ListAction::CreateRun(pid.clone(), mid.clone()));
    }
    ui.separator();
    if !map.potential && ui.button("Delete map…").clicked() {
        actions.push(ListAction::Delete(pid.clone(), mid.clone()));
    }
    // Properties last, as in WinOLS.
    ui.separator();
    if ui.button("Map properties…").clicked() {
        actions.push(ListAction::Props(pid, mid));
    }
}

impl MapsUi {
    /// Carry out what the list asked for, once the packs are no longer borrowed.
    pub(super) fn list_action(&mut self, action: ListAction, project: &mut Project, grid: &mut HexGrid) {
        self.list_action_with_prefs(action, project, grid, None);
    }

    pub(super) fn list_action_with_prefs(
        &mut self,
        action: ListAction,
        project: &mut Project,
        grid: &mut HexGrid,
        prefs: Option<&mut MapPreferences>,
    ) {
        // A delayed action may also arrive from another view of the map.
        if !project.is_writable()
            && !matches!(
                action,
                ListAction::Pick(..)
                    | ListAction::Open(..)
                    | ListAction::Props(..)
                    | ListAction::Fold(..)
                    | ListAction::Manage(..)
                    | ListAction::Export(..)
                    | ListAction::ExportKept(..)
                    | ListAction::ExportValues(..)
                    | ListAction::Labels(..)
                    | ListAction::CancelRename
            )
        {
            return;
        }
        // Delayed menu, keyboard and drag operations use the live pack type.
        let source = |id: &str| project.pack(id).is_none_or(Pack::is_source);
        match &action {
            ListAction::Confirm(id, ids) if source(id) => {
                self.copy_maps_to(project, id, ids);
                return;
            }
            ListAction::Dismiss(id, ids) | ListAction::Restore(id, ids) if source(id) => {
                self.set_source_hidden(project, id, ids, matches!(&action, ListAction::Dismiss(..)));
                return;
            }
            ListAction::Delete(id, _)
            | ListAction::NewFolder(id, _)
            | ListAction::StartRename(RenameTarget::Folder(id, _) | RenameTarget::Pack(id), _)
            | ListAction::DuplicatePack(id)
            | ListAction::DeleteFolder(id, _)
            | ListAction::DuplicateMap(id, _)
            | ListAction::CopyNext(id, _)
            | ListAction::CreateRun(id, _)
            | ListAction::MovePack(id, _)
                if source(id) =>
            {
                return;
            }
            ListAction::Merge(from, to) | ListAction::Move { from, to, .. } if source(from) || source(to) => return,
            ListAction::Copy { to, .. } if source(to) => return,
            _ => {}
        }
        match action {
            ListAction::Define => self.define_from(grid, Some(&*project)),
            ListAction::Pick(p, m) => {
                let Some(map) = project.pack(&p).and_then(|pack| pack.map(&m)) else { return };
                grid.select_ranges(map.cell_ranges());
                self.picked = Some((p, m));
                self.focus = None;
            }
            ListAction::Open(p, m) => self.open_window(&p, &m),
            ListAction::Delete(p, m) => self.confirm_delete = Some((p, m)),
            ListAction::Props(p, m) => self.properties(project, &p, &m),
            ListAction::Toggle(id, on) => self.report(project.set_pack_enabled(&id, on)),
            ListAction::Fold(key) => {
                if !self.folded.remove(&key) {
                    self.folded.insert(key);
                }
            }
            ListAction::NewPack => {
                let names: HashSet<String> = project.pack_list().map(|(p, _)| p.name.clone()).collect();
                let name = (1..)
                    .map(|n| if n == 1 { "New map set".to_string() } else { format!("New map set {n}") })
                    .find(|n| !names.contains(n))
                    .unwrap();
                let pack = Pack::new(&name, Origin::User);
                let id = pack.pack_id.clone();
                if self.change_packs(project, "new pack", vec![(id.clone(), Some(pack))]) {
                    self.show_project_maps();
                    self.renaming = Some(Renaming { target: RenameTarget::Pack(id), text: name, focused: false });
                }
            }
            ListAction::NewFolder(pack_id, under) => {
                let Some(pack) = project.pack(&pack_id) else { return };
                let (after, path) = crate::maps_ui::list::add_folder(pack, &under);
                self.unfold_pack(project, &pack_id);
                self.folded.remove(&crate::maps_ui::list::folder_key(&pack_id, &under));
                if self.change_packs(project, "new folder", vec![(pack_id.clone(), Some(after))]) {
                    let text = crate::maps_ui::list::leaf(&path).to_string();
                    self.renaming = Some(Renaming { target: RenameTarget::Folder(pack_id, path), text, focused: false });
                }
            }
            ListAction::NewFolderHere => {
                let picked = self.picked.as_ref().and_then(|(p, m)| {
                    project.pack(p).filter(|pack| !pack.is_source()).and_then(|pack| pack.map(m)).map(|map| (p.clone(), map.folder.clone()))
                });
                let first_pack = default_pack(project).map(|p| p.pack_id.clone());
                let (pack_id, under) = match picked {
                    Some(x) => x,
                    None => match first_pack {
                        Some(id) => (id, String::new()),
                        None => {
                            let pack = Pack::new(DEFAULT_PACK_NAME, Origin::User);
                            let id = pack.pack_id.clone();
                            if !self.change_packs(project, "new pack", vec![(id.clone(), Some(pack))]) {
                                return;
                            }
                            (id, String::new())
                        }
                    },
                };
                self.list_action(ListAction::NewFolder(pack_id, under), project, grid);
            }
            ListAction::StartRename(target, text) => self.renaming = Some(Renaming { target, text, focused: false }),
            ListAction::CancelRename => self.renaming = None,
            ListAction::CommitRename => {
                let Some(r) = self.renaming.take() else { return };
                match r.target {
                    RenameTarget::Pack(ref id) | RenameTarget::Folder(ref id, _) if source(id) => {}
                    RenameTarget::Pack(id) => {
                        let Some(mut pack) = project.pack(&id).cloned() else { return };
                        let name = r.text.trim();
                        if name.is_empty() || name == pack.name {
                            return;
                        }
                        pack.name = name.to_string();
                        self.change_packs(project, &format!("rename pack {name}"), vec![(id, Some(pack))]);
                    }
                    RenameTarget::Folder(id, path) => {
                        let Some(pack) = project.pack(&id) else { return };
                        match crate::maps_ui::list::rename_folder(pack, &path, &r.text) {
                            Some(after) if after != *pack => {
                                self.change_packs(project, &format!("rename folder {}", r.text.trim()), vec![(id, Some(after))]);
                            }
                            Some(_) => {}
                            None => self.problem = Some(format!("\"{}\" is taken here or not a folder name", r.text.trim())),
                        }
                    }
                }
            }
            ListAction::DuplicatePack(id) => {
                if let Some(pack) = project.pack(&id) {
                    let copy = crate::maps_ui::list::duplicate_pack(pack);
                    self.change_packs(project, &format!("duplicate {}", pack.name.clone()), vec![(copy.pack_id.clone(), Some(copy))]);
                }
            }
            ListAction::Manage(id) => self.open_manager(Some(&id), None),
            ListAction::Export(id, csv) => {
                if let Some(pack) = project.pack(&id) {
                    self.problem = export_pack(pack, project, &grid.image, csv).err();
                }
            }
            ListAction::ExportValues(ids) => self.problem = values_csv::from_list(project, grid, &ids).err(),
            ListAction::ExportKept(a) => {
                if let Some(dest) = rfd::FileDialog::new().set_title("Export imported file").set_file_name(&a.file_name).save_file() {
                    self.problem = project
                        .attachment_path(&a)
                        .map_err(|e| e.to_string())
                        .and_then(|from| std::fs::copy(from, &dest).map(drop).map_err(|e| e.to_string()))
                        .err()
                        .map(|e| format!("Not exported: {e}"));
                }
            }
            ListAction::DeletePack(id) => self.confirm_pack_delete = Some(id),
            ListAction::Merge(source, target) => {
                if let (Some(s), Some(t)) = (project.pack(&source), project.pack(&target)) {
                    let plan = crate::maps_ui::list::merge_plan(t, s);
                    self.merging = Some(Merging { target, source, plan, keep_source: false });
                }
            }
            ListAction::DeleteFolder(id, path) => {
                if let Some(pack) = project.pack(&id) {
                    let after = crate::maps_ui::list::delete_folder(pack, &path);
                    self.change_packs(project, &format!("delete folder {}", crate::maps_ui::list::leaf(&path)), vec![(id, Some(after))]);
                }
            }
            ListAction::DuplicateMap(p, m) => {
                if let Some((after, new_id)) = project.pack(&p).and_then(|pack| crate::maps_ui::list::duplicate_map(pack, &m))
                    && self.change_packs(project, "duplicate map", vec![(p.clone(), Some(after))])
                {
                    self.picked = Some((p, new_id));
                }
            }
            ListAction::CopyNext(p, m) => {
                let Some(pack) = project.pack(&p) else { return };
                let Some((after, new_id)) = crate::maps_ui::list::copy_to_next(pack, &m) else { return };
                let Some(new) = after.map(&new_id) else { return };
                if let Err(e) = new.validate(grid.image.len()) {
                    self.problem = Some(format!("No room for the next map: {e}"));
                    return;
                }
                let label = format!("copy {} to {:X}", new.name, new.address);
                let ranges = new.cell_ranges();
                if self.change_packs(project, &label, vec![(p.clone(), Some(after))]) {
                    grid.select_ranges(ranges);
                    self.picked = Some((p, new_id));
                }
            }
            ListAction::CreateRun(p, m) => self.selection_tools.create_run(project, &p, &m),
            ListAction::Labels(p, command) => self.selection_tools.label_command(project, grid, &p, command),
            ListAction::Copy { from, map, to, folder } => {
                let (Some(a), Some(b)) = (project.pack(&from), project.pack(&to)) else { return };
                let name = a.map(&map).map(|m| m.name.clone()).unwrap_or_default();
                if let Some((after, new_id)) = crate::maps_ui::list::copy_map(a, &map, b, &folder)
                    && self.change_packs(project, &format!("copy {name}"), vec![(to.clone(), Some(after))])
                {
                    self.picked = Some((to, new_id));
                }
            }
            ListAction::MovePack(id, to) => {
                let before = pack_order(project);
                let name = project.pack(&id).map(|p| p.name.clone()).unwrap_or_default();
                match project.move_pack(&id, to) {
                    Ok(()) => {
                        let after = pack_order(project);
                        if after != before {
                            self.undo_steps.push((format!("move pack {name}"), Vec::new(), Some((before, after))));
                            self.generation += 1;
                        }
                    }
                    Err(e) => self.problem = Some(format!("Not saved: {e}")),
                }
            }
            ListAction::Confirm(p, ids) => {
                let Some(pack) = project.pack(&p) else { return };
                let Some(after) = pack.confirmed(&ids) else { return };
                let label = many_label("confirm", pack, &ids);
                self.change_packs(project, &label, vec![(p, Some(after))]);
            }
            ListAction::Dismiss(p, ids) => {
                let Some(pack) = project.pack(&p) else { return };
                let Some(after) = pack.with_dismissed(&ids) else { return };
                let label = many_label("dismiss", pack, &ids);
                // change_packs retires missing (pack, map) pairs, including the pick.
                self.change_packs(project, &label, vec![(p, Some(after))]);
            }
            ListAction::Restore(p, ids) => {
                let Some(pack) = project.pack(&p) else { return };
                let Some(after) = pack.with_restored(&ids) else { return };
                let label = if ids.len() == 1 {
                    format!(
                        "restore {}",
                        pack.dismissed.iter().find(|d| d.map.map_id == ids[0]).map(|d| d.map.name.clone()).unwrap_or_default()
                    )
                } else {
                    format!("restore {} maps", ids.len())
                };
                self.change_packs(project, &label, vec![(p, Some(after))]);
            }
            ListAction::Move { from, map, to, folder } => {
                let (Some(a), Some(b)) = (project.pack(&from), project.pack(&to)) else { return };
                let Some(mi) = a.maps.iter().position(|m| m.map_id == map) else { return };
                let name = a.maps[mi].name.clone();
                let changed = crate::maps_ui::list::move_map(a, &map, b, &folder);
                if changed.is_empty() || (changed.len() == 1 && changed[0] == *a) {
                    return;
                }
                // move_map appends the moved definition to the second pack.
                // Resolve its old row before saving but only change tags on success.
                let track = prefs.and_then(|prefs| {
                    let moved = changed.get(1)?.maps.last()?;
                    let pi = project.pack_list().position(|(p, _)| p.pack_id == from)?;
                    self.hidden_cache.personal.prepare(project, prefs, false);
                    Some((prefs, (pi, mi), moved.map_id.clone()))
                });
                let changes = changed.into_iter().map(|p| (p.pack_id.clone(), Some(p))).collect();
                if self.change_packs(project, &format!("move {name}"), changes)
                    && let Some((prefs, source, moved)) = track
                {
                    self.hidden_cache.flags.follow_move(project, (&from, &map), (to.clone(), moved.clone()));
                    self.hidden_cache.personal.remember_move(prefs, source, (from, map), (to, moved));
                }
            }
        }
    }

    /// The list's marks for a map. Whether it changed is kept
    /// until the bytes or the maps change.
    pub(super) fn marks(
        &mut self,
        index: crate::maps_ui::list::MapIndex,
        pack: &Pack,
        grid: &HexGrid,
        generation: u64,
    ) -> crate::maps_ui::list::Marks {
        let map = &pack.maps[index.1];
        let key = (grid.image.revision(), generation);
        if self.changed_cache.0 != key {
            self.changed_cache = (key, std::collections::HashMap::new());
        }
        let changed = *self.changed_cache.1.entry(index).or_insert_with(|| map.is_changed(&grid.image));
        let open = self.windows.iter().any(|w| w.open && w.pack_id == pack.pack_id && w.map_id == map.map_id);
        crate::maps_ui::list::Marks {
            open,
            changed,
            commented: !map.comment.trim().is_empty(),
            potential: map.potential,
            flag: self.hidden_cache.flags.of(&pack.pack_id, &map.map_id),
            ..self.hidden_cache.personal.marks(index)
        }
    }

    /// TunerPro's Item summary list: every map the list shows (its filters
    /// apply), with its type, place, stored value and shown value. A click
    /// picks it and selects it in the hex view; a double-click opens it.
    pub(super) fn summary_window(&mut self, ctx: &egui::Context, project: &Project, grid: &mut HexGrid) {
        if !self.summary_open {
            return;
        }
        let packs: Vec<_> = project.pack_list().collect();
        self.hidden_cache.refresh(&self.controls.filters, project, Some(&project.versions().working_base_version_id), 0, grid, &packs);
        let filter = &self.controls.search;
        let hidden = &self.hidden_cache.hidden;
        let items: Vec<_> = packs
            .iter()
            .enumerate()
            .filter(|(_, (pack, on))| *on && map_tree::visible(pack, &self.map_providers, &self.controls.hidden_sources))
            .flat_map(|(pi, (p, _))| p.maps.iter().enumerate().map(move |(mi, m)| ((pi, mi), &p.pack_id, m)))
            .filter(|(index, _, m)| {
                m.element_id == project.active_element().element_id
                    && !hidden.contains(index)
                    && self.hidden_cache.personal.keeps(self.controls.personal_view, *index)
                    && matches_filter(m, filter)
            })
            .collect();
        // A click on a heading sorts the rows: the order is kept until the rows or the sort change.
        let state = (self.generation, project.pack_generation());
        let show_ids = self.controls.show_ids;
        let order = sorting::current(ctx, sorting::SUMMARY)
            .map(|sort| sorting::summary_rows(&mut self.summary_order, sort, &items, state, show_ids, grid));
        let mut open = true;
        let mut clicked = None;
        let mut opened = None;
        dialog::window(ctx, format!("Item summary  ·  {} items", items.len()))
            .id(egui::Id::unique("item-summary"))
            .open(&mut open)
            .default_size([760.0, 320.0])
            .show(ctx, |ui| {
                use egui_extras::{Column, TableBuilder};
                if items.is_empty() {
                    ui.weak("No items match the active filters and enabled packs.");
                    return;
                }
                let row_height = ui.text_style_height(&egui::TextStyle::Body).max(ui.text_style_height(&egui::TextStyle::Monospace)) + 3.;
                TableBuilder::new(ui)
                    .striped(true)
                    .resizable(true)
                    .sense(Sense::click())
                    .column(Column::initial(260.0).at_least(80.0).clip(true))
                    .column(Column::initial(70.0))
                    .column(Column::initial(80.0))
                    .column(Column::initial(110.0))
                    .column(Column::remainder().at_least(80.0).clip(true))
                    .header(row_height + 3., |mut h| {
                        for (column, t) in ["Item name", "Type", "Location", "Hex", "Calculated"].into_iter().enumerate() {
                            h.col(|ui| sorting::heading(ui, sorting::SUMMARY, t, column, |ui, button| ui.add(button)));
                        }
                    })
                    .body(|body| {
                        body.rows(row_height, items.len(), |mut row| {
                            let (_, pid, m) = items[order.map_or(row.index(), |sorted| sorted[row.index()])];
                            let mid = &m.map_id;
                            let picked = self.picked.as_ref().is_some_and(|(p, x)| p == pid && x == mid);
                            row.set_selected(picked);
                            let kind = crate::maps_ui::list::ItemKind::of(m);
                            let (hex, calc) = summary_values(m, &grid.image, kind);
                            let texts = [
                                label_of(m, self.controls.show_ids),
                                kind.label().trim_end_matches('s').to_string(),
                                format!("{:X}", m.address),
                                hex,
                                calc,
                            ];
                            for (column, text) in texts.into_iter().enumerate() {
                                row.col(|ui| {
                                    let label = egui::RichText::new(&text);
                                    let label = if matches!(column, 2 | 3) { label.monospace() } else { label };
                                    ui.add(egui::Label::new(label).truncate().selectable(false)).on_hover_text(text);
                                });
                            }
                            let r = row.response();
                            if r.clicked() {
                                clicked = Some((pid.clone(), mid.clone()));
                            }
                            if r.double_clicked() {
                                opened = Some((pid.clone(), mid.clone()));
                            }
                        });
                    });
            });
        self.summary_open = open;
        if let Some((p, m)) = clicked {
            if let Some(map) = project.pack(&p).and_then(|k| k.map(&m)) {
                grid.select_ranges(map.cell_ranges());
                grid.jump(map.address as usize);
            }
            self.pick(project, &p, &m);
        }
        if let Some((p, m)) = opened {
            self.open_window(&p, &m);
        }
    }
}

/// One map in the list: ID and name on the left (cut short if need be), size
/// and address on the right, the whole row clickable.
/// A map dropped on a pack or folder: moved, or copied when Ctrl is held.
fn drop_map(ui: &Ui, d: &DragMap, to: &str, folder: &str) -> ListAction {
    let (from, map, to, folder) = (d.pack_id.clone(), d.map_id.clone(), to.to_string(), folder.to_string());
    if ui.input(|i| i.modifiers.command || i.modifiers.ctrl) {
        ListAction::Copy { from, map, to, folder }
    } else {
        ListAction::Move { from, map, to, folder }
    }
}

/// What a tree row reported.
struct TreeOut {
    row: egui::Response,
    /// The fold arrow was clicked.
    chevron: bool,
    /// The on/off box was clicked.
    check: bool,
    /// Renaming ended: `true` to keep the new name, `false` to leave it.
    rename_done: Option<bool>,
    /// Where the grey text on the right starts.
    right_x: f32,
}

/// "confirm KF 4×2 @ 100" for one map, "confirm 12 maps" for more.
fn many_label(verb: &str, pack: &Pack, ids: &[String]) -> String {
    match ids {
        [one] => format!("{verb} {}", pack.map(one).map(|m| m.name.as_str()).unwrap_or("map")),
        _ => format!("{verb} {} maps", ids.len()),
    }
}

/// Text size in the map list.
const LIST_FONT: f32 = 11.5;

enum RowKind<'a> {
    Heading,
    DefaultPack,
    SourcePack,
    SourceChild,
    Map { address: &'a str, width: f32 },
}

/// Height of one map list row.
pub(crate) const LIST_ROW_H: f32 = 17.0;

pub(crate) fn address_width(ui: &Ui, grid: &HexGrid) -> f32 {
    let last = format!("{:X}", grid.image.len().saturating_sub(1));
    ui.painter().layout_no_wrap(last, FontId::monospace(LIST_FONT - 1.5), Color32::WHITE).size().x + 4.0
}

fn group_icon(kind: crate::maps_ui::list::ItemKind) -> char {
    match kind {
        crate::maps_ui::list::ItemKind::Constant => glyph::VALUE,
        crate::maps_ui::list::ItemKind::Flag => glyph::CHECK,
        crate::maps_ui::list::ItemKind::Table => glyph::TABLE,
    }
}

fn map_icon(shape: Shape) -> char {
    match shape {
        Shape::Value => glyph::VALUE,
        Shape::Curve => glyph::CURVE,
        Shape::Table => glyph::TABLE,
    }
}

/// A lightweight, read-only tree row for views which cannot borrow the
/// project while drawing. Shares the main list's geometry and icons.
pub(crate) enum BrowseRow {
    Heading { key: String, text: String, depth: usize, count: usize, group: Option<crate::maps_ui::list::ItemKind> },
    Map { id: String, text: String, depth: usize, start: usize, shape: Shape, size: String, marks: crate::maps_ui::list::Marks },
}

impl BrowseRow {
    pub(crate) fn map(map: &MapDef, depth: usize, show_ids: bool, personal: crate::maps_ui::list::Marks) -> Self {
        Self::Map {
            id: map.map_id.clone(),
            text: label_of(map, show_ids),
            depth,
            start: map.extent().start,
            shape: map.shape(),
            size: map.size_text(),
            marks: crate::maps_ui::list::Marks { potential: map.potential, ..personal },
        }
    }

    /// The ID of a map row (none for a heading).
    pub(crate) fn map_id(&self) -> Option<&str> {
        match self {
            Self::Map { id, .. } => Some(id),
            Self::Heading { .. } => None,
        }
    }

    /// The fold depth of the row.
    pub(crate) fn depth(&self) -> usize {
        match self {
            Self::Map { depth, .. } | Self::Heading { depth, .. } => *depth,
        }
    }

    /// A map row for a list that selects several maps: `selected` is drawn as
    /// the selection, and the caller reads the click's keys from the returned
    /// response. None for a heading (use [`BrowseRow::clicked`]).
    pub(crate) fn show_map(&self, ui: &mut Ui, width: f32, colours: &crate::theme::Colours, selected: bool) -> Option<egui::Response> {
        let Self::Map { text, depth, start, shape, size, marks, .. } = self else { return None };
        let address = format!("{start:X}");
        let out = tree_row(
            ui,
            false,
            LIST_ROW_H,
            *depth,
            None,
            map_icon(*shape),
            text,
            size,
            selected,
            false,
            None,
            None,
            RowKind::Map { address: &address, width },
        );
        if marks.any() {
            mark_row(ui, &out.row, out.right_x, *marks, text, colours);
        }
        Some(out.row.on_hover_text(format!("{text}  ·  {size}  ·  0x{address}")))
    }

    pub(crate) fn clicked(
        &self,
        ui: &mut Ui,
        width: f32,
        colours: &crate::theme::Colours,
        active_id: Option<&str>,
        folded: &std::collections::HashSet<String>,
    ) -> bool {
        match self {
            Self::Heading { key, text, depth, count, group } => {
                let open = !folded.contains(key);
                let icon = if let Some(kind) = group {
                    group_icon(*kind)
                } else if *depth == 0 {
                    glyph::PACK
                } else if open {
                    glyph::FOLDER_OPEN
                } else {
                    glyph::FOLDER
                };
                let out = tree_row(
                    ui,
                    false,
                    LIST_ROW_H,
                    *depth,
                    Some(open),
                    icon,
                    text,
                    &count.to_string(),
                    false,
                    false,
                    None,
                    None,
                    RowKind::Heading,
                );
                out.chevron || out.row.on_hover_text(text).clicked()
            }
            Self::Map { id, text, depth, start, shape, size, marks } => {
                let address = format!("{start:X}");
                let out = tree_row(
                    ui,
                    false,
                    LIST_ROW_H,
                    *depth,
                    None,
                    map_icon(*shape),
                    text,
                    size,
                    active_id == Some(id.as_str()),
                    false,
                    None,
                    None,
                    RowKind::Map { address: &address, width },
                );
                if marks.any() {
                    mark_row(ui, &out.row, out.right_x, *marks, text, colours);
                }
                out.row.on_hover_text(format!("{text}  ·  {size}  ·  0x{address}")).clicked()
            }
        }
    }
}

/// One row of the map tree, Explorer style: fold arrow, optional on/off box,
/// icon, name (or a name field while renaming), and grey text on the right.
#[allow(clippy::too_many_arguments)]
fn tree_row(
    ui: &mut Ui,
    writable: bool,
    h: f32,
    depth: usize,
    chevron: Option<bool>,
    icon: char,
    text: &str,
    right: &str,
    selected: bool,
    dim: bool,
    check: Option<bool>,
    renaming: Option<&mut Renaming>,
    kind: RowKind<'_>,
) -> TreeOut {
    let palette = crate::theme::pal();
    let icons = |size: f32| FontId::new(size, egui::FontFamily::Name("icons".into()));
    let (rect, row) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), h), if writable { Sense::click_and_drag() } else { Sense::click() });
    row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let drop_here = writable
        && !matches!(kind, RowKind::SourcePack | RowKind::SourceChild)
        && chevron.is_some()
        && (row.dnd_hover_payload::<DragMap>().is_some() || (check.is_some() && row.dnd_hover_payload::<DragPack>().is_some()));
    if drop_here {
        ui.painter().rect_filled(rect, 4.0, palette.checked);
        ui.painter().rect_stroke(rect, 4.0, Stroke::new(1.5, palette.accent), StrokeKind::Inside);
    } else if selected {
        ui.painter().rect_filled(rect, 4.0, ui.visuals().selection.bg_fill);
    } else if row.hovered() {
        ui.painter().rect_filled(rect, 4.0, palette.hover_flat);
    }
    crate::kit::focus_ring(ui, &row);
    let ink = if selected && !drop_here { palette.selection_ink() } else { palette.ink };
    let muted = if selected && !drop_here { ink } else { palette.muted };
    let cy = rect.center().y;
    // Only map rows need an address column. Headers start at the edge
    // and deep folders keep enough space for their names in a narrow panel.
    let mut x = rect.left() + 3.0;
    let indent = if let RowKind::Map { address, width } = kind {
        ui.painter().text(
            Pos2::new(x, cy),
            Align2::LEFT_CENTER,
            address,
            FontId::monospace(LIST_FONT - 1.5),
            if dim { muted } else { ink },
        );
        x += width;
        depth.saturating_sub(1)
    } else {
        depth
    };
    // Reserve the missing checkbox / disclosure space for headings below
    // a pack, so a child folder or the DTC table never looks like a root.
    let extra = if matches!(kind, RowKind::Heading) && depth > 0 && check.is_none() {
        if chevron.is_none() {
            28.0
        } else if depth > 1 {
            14.0
        } else {
            0.0
        }
    } else {
        0.0
    };
    x += (indent as f32 * 14.0 + extra).min(rect.width() * 0.24);
    let mut out = TreeOut { chevron: false, check: false, rename_done: None, row: row.clone(), right_x: rect.right() };
    if let Some(open) = chevron {
        let c = Rect::from_center_size(Pos2::new(x + 6.0, cy), Vec2::new(12.0, h));
        let cr = ui.interact(c, row.id.with("fold"), Sense::click());
        let g = if open { glyph::CHEVRON_DOWN } else { glyph::CHEVRON_RIGHT };
        ui.painter().text(c.center(), Align2::CENTER_CENTER, g, icons(9.0), if cr.hovered() { ink } else { muted });
        out.chevron = cr.clicked();
        x += 12.0;
    }
    if let Some(on) = check {
        let b = Rect::from_center_size(Pos2::new(x + 6.0, cy), Vec2::splat(12.0));
        let br = ui.interact(b.expand(3.0), row.id.with("on"), if writable { Sense::click() } else { Sense::hover() }).on_hover_text(
            if writable { "Switched on: its maps are shaded in the hex view and plot" } else { "The project is open read-only" },
        );
        if on {
            ui.painter().rect_filled(b, 3.0, crate::chrome::icon_colour(writable));
            ui.painter().text(b.center(), Align2::CENTER_CENTER, glyph::CHECK, icons(10.0), palette.on_accent);
        } else {
            ui.painter().rect_stroke(b, 3.0, Stroke::new(1.0, if br.hovered() { ink } else { muted }), StrokeKind::Inside);
        }
        out.check = writable && br.clicked();
        x += 16.0;
    }
    let tint = if dim || selected { muted } else { palette.accent };
    ui.painter().text(Pos2::new(x + 6.0, cy), Align2::CENTER_CENTER, icon, icons(11.0), tint);
    x += 16.0;
    let mono = FontId::monospace(LIST_FONT - 1.5);
    let right_w = if right.is_empty() {
        0.0
    } else {
        let g = ui.painter().layout_no_wrap(right.to_string(), mono.clone(), muted);
        let w = g.size().x;
        ui.painter().galley(Pos2::new(rect.right() - 6.0 - w, cy - g.size().y / 2.0), g, muted);
        w + 10.0
    };
    out.right_x = rect.right() - right_w;
    let right_edge = match kind {
        RowKind::DefaultPack => default_badge(ui, &row, text, out.right_x),
        RowKind::SourcePack => {
            let rect = Rect::from_min_max(Pos2::new(out.right_x - 52., rect.top()), Pos2::new(out.right_x, rect.bottom()));
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Read only", FontId::proportional(10.5), muted);
            let badge = ui.interact(rect, row.id.with("source-pack"), Sense::hover());
            badge.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Read-only pack {text}")));
            badge.on_hover_text("Source definitions stay unchanged. Map properties saves edits in your own map set.");
            rect.left()
        }
        _ => out.right_x,
    };
    let name_rect = Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new((right_edge - 4.0).max(x), rect.bottom()));
    if let Some(r) = renaming {
        let field = ui
            .put(name_rect.shrink2(Vec2::new(0.0, 1.0)), egui::TextEdit::singleline(&mut r.text).margin(Vec2::new(4.0, 1.0)))
            .labelled_by(row.id);
        if !r.focused {
            field.request_focus();
            r.focused = true;
        } else if field.lost_focus() {
            out.rename_done = Some(!ui.input(|i| i.key_pressed(Key::Escape)));
        }
    } else {
        let font = if depth == 0 && (chevron.is_some() || matches!(kind, RowKind::DefaultPack)) {
            FontId::new(LIST_FONT, egui::FontFamily::Name("semibold".into()))
        } else {
            FontId::proportional(LIST_FONT)
        };
        let colour = if dim { muted } else { ink };
        ui.painter().with_clip_rect(name_rect).text(Pos2::new(x, cy), Align2::LEFT_CENTER, text, font, colour);
    }
    out
}

/// Draw status marks beside the map's size. Only the open window's ×
/// accepts clicks. Return true when it was pressed.
fn mark_row(
    ui: &mut Ui,
    row: &egui::Response,
    right_x: f32,
    marks: crate::maps_ui::list::Marks,
    name: &str,
    colours: &crate::theme::Colours,
) -> bool {
    let palette = crate::theme::pal();
    let shown = [marks.flag.is_some(), marks.favourite, marks.advanced, marks.potential, marks.changed, marks.commented];
    let n = shown.iter().filter(|m| **m).count() as f32;
    let right = right_x - 2.0 - if marks.open { LIST_ROW_H } else { 0. };
    let cy = row.rect.center().y;
    let area = Rect::from_min_max(Pos2::new(right - 2.0 - n * 12.0, row.rect.top()), Pos2::new(right, row.rect.bottom()));
    let painter = ui.painter();
    painter.rect_filled(area, 0.0, ui.visuals().panel_fill.gamma_multiply(0.9));
    let mut x = area.left() + 6.0;
    if let Some(flag) = marks.flag {
        flags::paint(painter, Pos2::new(x, cy), flag);
        x += 12.0;
    }
    if marks.favourite {
        let star = (0..10)
            .map(|i| {
                let angle = std::f32::consts::PI * (i as f32 / 5.0 - 0.5);
                Pos2::new(x, cy) + Vec2::angled(angle) * if i % 2 == 0 { 5.0 } else { 2.4 }
            })
            .collect();
        painter.add(egui::Shape::closed_line(star, Stroke::new(1.3, palette.warning())));
        x += 12.0;
    }
    if marks.advanced {
        painter.text(Pos2::new(x, cy), Align2::CENTER_CENTER, "A", FontId::proportional(11.0), palette.muted);
        x += 12.0;
    }
    if marks.potential {
        painter.circle_filled(Pos2::new(x, cy), 5.0, colours.potential);
        painter.text(Pos2::new(x, cy), Align2::CENTER_CENTER, "!", FontId::proportional(9.0), Color32::BLACK);
        x += 12.0;
    }
    if marks.changed {
        painter.circle_filled(Pos2::new(x, cy), 4.0, colours.changed);
        x += 12.0;
    }
    if marks.commented {
        let r = Rect::from_center_size(Pos2::new(x, cy), Vec2::new(8.0, 7.0));
        painter.rect_stroke(r, 1.0, Stroke::new(1.2, palette.muted), StrokeKind::Inside);
        painter.hline(r.x_range().shrink(2.0), cy, Stroke::new(1.0, palette.muted));
    }
    let what = marks.describe();
    let r = ui.interact(area, row.id.with("marks"), Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{name}: {what}")));
    r.on_hover_text(format!("This map is {}", what.replace("comment", "commented")));
    if !marks.open {
        return false;
    }
    let rect = Rect::from_min_size(area.right_top(), Vec2::splat(LIST_ROW_H));
    let button = ui.interact(rect, row.id.with("close-map"), Sense::click());
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Close map window {name}")));
    let hover = button.hovered();
    painter.rect_filled(rect, 3., if hover { palette.close_red } else { palette.checked });
    crate::kit::glyph(ui, rect.center(), crate::chrome::icon::CLOSE, 9., if hover { Color32::WHITE } else { palette.accent });
    crate::kit::focus_ring(ui, &button);
    button.on_hover_text(format!("Close map window {name}")).clicked()
}

/// Leave the disclosure arrow and pack name at the left edge of the panel.
fn default_badge(ui: &mut Ui, row: &egui::Response, name: &str, right: f32) -> f32 {
    let palette = crate::theme::pal();
    let rect = Rect::from_min_max(Pos2::new(right - 45.0, row.rect.top() + 1.0), Pos2::new(right - 1.0, row.rect.bottom() - 1.0));
    ui.painter().rect_filled(rect, 3.0, palette.accent);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Default", FontId::proportional(10.5), palette.on_accent);
    let badge = ui.interact(rect, row.id.with("default-pack"), Sense::hover());
    badge.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Default pack {name}")));
    badge.on_hover_text("Project maps is the default for new definitions and copies.");
    rect.left()
}

/// "2 value tables, 4 symbols and 1 fault table also read", or nothing when the
/// file has none (the import window's line under "N maps read").
pub(super) fn section_counts(pack: &le_core::maps::Pack) -> Option<String> {
    let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let parts: Vec<String> = [
        (pack.value_tables.len(), "value table", "value tables"),
        (pack.symbols.len(), "symbol", "symbols"),
        (pack.fault_tables.len(), "fault table", "fault tables"),
        (pack.patches.len(), "patch", "patches"),
    ]
    .into_iter()
    .filter(|(n, _, _)| *n > 0)
    .map(|(n, one, many)| plural(n, one, many))
    .collect();
    (!parts.is_empty()).then(|| format!("Also read: {}.", parts.join(", ")))
}

#[cfg(test)]
mod tests;
