//! Show this editor's map dialogs first, followed by those of other open versions.
use super::*;
use crate::chrome::{icon, semibold};
use crate::kit;
use crate::theme::pal;
use egui::{ViewportCommand, ViewportId};

const HEIGHT: f32 = 22.;

#[derive(Clone, Copy)]
enum Owner<'a> {
    Local(usize),
    Sibling(&'a SiblingDialog),
}

impl MapsUi {
    pub(super) fn open_map_dialogs(&mut self, ui: &mut Ui, project: &Project, address_width: f32) {
        let local = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, window)| window.open)
            .map(|(index, window)| (Owner::Local(index), &window.pack_id, &window.map_id));
        let siblings = self.sibling_dialogs.iter().map(|peer| (Owner::Sibling(peer), &peer.pack_id, &peer.map_id));
        let dialogs: Vec<_> = local
            .chain(siblings)
            .filter_map(|(owner, pack_id, map_id)| {
                let pack = project.pack(pack_id)?;
                let map = pack.map(map_id)?;
                (map.element_id == project.active_element().element_id).then_some((owner, pack, map))
            })
            .collect();
        if dialogs.is_empty() {
            return;
        }
        let mut close_all = dialog_header(ui, dialogs.len());
        let visible = (ui.available_height() / (3. * HEIGHT)).floor().clamp(1., 4.) as usize;
        let mut raise = None;
        let mut close_local = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            egui::ScrollArea::vertical()
                .id_salt("open-map-dialogs")
                .min_scrolled_height(HEIGHT)
                .max_height(visible as f32 * HEIGHT)
                .auto_shrink([false, true])
                .show_rows(ui, HEIGHT, dialogs.len(), |ui, range| {
                    // Leave room for the floating scrollbar beside Close.
                    if dialogs.len() > visible {
                        ui.set_width(ui.available_width() - ui.spacing().scroll.bar_width);
                    }
                    for &(owner, pack, map) in &dialogs[range] {
                        let name = label_of(map, self.controls.show_ids);
                        let (name, selected, viewport, colour) = match owner {
                            Owner::Local(i) => (name, self.focus == Some(self.windows[i].serial), None, self.window_colour),
                            Owner::Sibling(peer) => (format!("{} · {name}", peer.version), peer.focused, Some(peer.viewport), peer.colour),
                        };
                        let (show, close) = dialog_row(ui, map, &name, address_width, selected, viewport, colour);
                        let mut close_one = close.clicked();
                        // Right-clicking either the name or the × targets this row.
                        show.union(close.clone()).context_menu(|ui| {
                            if ui.button("Close map window").clicked() {
                                close_one = true;
                                ui.close();
                            }
                            close_all |= close_all_item(ui);
                        });
                        match owner {
                            Owner::Local(index) if close_one => close_local = Some(index),
                            Owner::Local(_) if show.clicked() => raise = Some((&pack.pack_id, &map.map_id)),
                            Owner::Sibling(peer) if close_one => ui.ctx().send_viewport_cmd_to(peer.viewport, ViewportCommand::Close),
                            Owner::Sibling(peer) if show.clicked() => {
                                if ui.input(|i| i.raw.viewports.get(&peer.viewport).and_then(|v| v.minimized) == Some(true)) {
                                    ui.ctx().send_viewport_cmd_to(peer.viewport, ViewportCommand::Minimized(false));
                                }
                                ui.ctx().send_viewport_cmd_to(peer.viewport, ViewportCommand::Focus);
                            }
                            _ => {}
                        }
                        show.on_hover_text(format!(
                            "{name}  ·  0x{:X}\n{}\nBring this map dialog to the front",
                            map.address,
                            pack.display_name()
                        ));
                        close.on_hover_text(format!("Close map dialog {name}"));
                    }
                });
        });
        if close_all {
            self.close_all_map_windows(ui.ctx());
        } else if let Some(index) = close_local {
            self.windows[index].open = false;
        } else if let Some((pack, map)) = raise {
            self.open_window(pack, map);
        }
        ui.separator();
    }
}

pub(super) fn close_all_item(ui: &mut Ui) -> bool {
    let close = ui.button("Close all map windows").on_hover_text("Close map windows for every open version of this project.");
    if close.clicked() {
        ui.close();
    }
    close.clicked()
}

/// The entire heading opens the menu with either mouse button.
fn dialog_header(ui: &mut Ui, count: usize) -> bool {
    let p = pal();
    let title = format!("Open map dialogs ({count})");
    let (rect, header) = ui.allocate_exact_size(Vec2::new(ui.available_width(), HEIGHT), Sense::click());
    header.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &title));
    if header.hovered() || header.context_menu_opened() {
        ui.painter().rect_filled(rect, 4., p.hover_flat);
    }
    let at = rect.left_center();
    kit::glyph(ui, at + Vec2::new(8., 0.), icon::WINDOWS, 12., p.accent);
    ui.painter().text(at + Vec2::new(20., 0.), Align2::LEFT_CENTER, title, semibold(LIST_FONT), p.ink);
    for x in [6., 11., 16.] {
        ui.painter().circle_filled(rect.right_center() - Vec2::new(x, 0.), 1.25, p.muted);
    }
    kit::focus_ring(ui, &header);
    let header = header.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Map window options");
    let mut menu = egui::Popup::menu(&header);
    if header.secondary_clicked() {
        menu = menu.open_memory(egui::SetOpenCommand::Bool(true));
    }
    menu.show(close_all_item).is_some_and(|r| r.inner)
}

fn dialog_row(
    ui: &mut Ui,
    map: &MapDef,
    name: &str,
    address_width: f32,
    selected: bool,
    viewport: Option<ViewportId>,
    colour: crate::chrome::WindowColour,
) -> (egui::Response, egui::Response) {
    let p = pal();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), HEIGHT), Sense::hover());
    let (main, end) = rect.split_left_right_at_x(rect.right() - HEIGHT);
    let id = ui.make_persistent_id(("map-dialog", viewport, &map.map_id));
    let show = ui.interact(main, id, Sense::click());
    let close = ui.interact(end, id.with("close"), Sense::click());
    show.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, selected, format!("Show map dialog {name} at 0x{:X}", map.address))
    });
    close.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Close map dialog {name} at 0x{:X}", map.address)));
    if selected || show.hovered() || show.context_menu_opened() {
        ui.painter().rect_filled(rect, 4., if selected { p.select } else { p.hover_flat });
    }
    let ink = if selected { p.selection_ink() } else { p.ink };
    let bar = Rect::from_center_size(main.left_center() + Vec2::new(3., 0.), Vec2::new(4., HEIGHT - 6.));
    ui.painter().rect_filled(bar, 2., colour.accent());
    let at = main.left_center() + Vec2::new(10., 0.);
    ui.painter().text(at, Align2::LEFT_CENTER, format!("{:X}", map.address), FontId::monospace(LIST_FONT - 1.5), ink);
    let mark = at + Vec2::new(address_width + 6., 0.);
    kit::glyph(ui, mark, map_icon(map.shape()), 11., if selected { ink } else { p.accent });
    let text = mark + Vec2::new(10., 0.);
    ui.painter().with_clip_rect(main.shrink(2.)).text(text, Align2::LEFT_CENTER, name, FontId::proportional(LIST_FONT), ink);
    if close.hovered() {
        ui.painter().rect_filled(end.shrink(1.), 3., p.close_red);
    }
    let tint = if close.hovered() {
        Color32::WHITE
    } else if selected {
        ink
    } else {
        p.muted
    };
    kit::glyph(ui, end.center(), icon::CLOSE, 10., tint);
    kit::focus_ring(ui, &show);
    kit::focus_ring(ui, &close);
    (show, close)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::extensions::tests::TempDir;
    use egui_kittest::{Harness, kittest::Queryable};

    fn panel(dir: &TempDir) -> (Harness<'static, MapsUi>, ViewportId) {
        let mut project = Project::create(&dir.0.join("Maps.ltproj"), "Maps", vec![0; 64]).unwrap();
        let mut pack = Pack::new(DEFAULT_PACK_NAME, Origin::User);
        let map = MapDef::new("Torque", &project.manifest().elements[0].element_id, 16, 1, 1, le_core::DataMode::U8);
        let mut maps = MapsUi::new();
        maps.open_window(&pack.pack_id, &map.map_id);
        maps.focus = None;
        let viewport = ViewportId::from_hash_of("other version");
        maps.sibling_dialogs.push(SiblingDialog {
            pack_id: pack.pack_id.clone(),
            map_id: map.map_id.clone(),
            version: "Stage 1".into(),
            colour: crate::chrome::WindowColour(1),
            viewport,
            focused: true,
        });
        pack.maps.push(map);
        project.save_pack(pack).unwrap();
        let mut h = crate::test_harness()
            .with_size([290., 320.])
            .with_context_setup(|ctx| {
                crate::theme::apply(ctx);
                ctx.set_embed_viewports(false);
            })
            .build_ui_state(
                move |ui, maps: &mut MapsUi| {
                    ui.ctx().show_viewport_deferred(viewport, Default::default(), |_, _| {});
                    maps.open_map_dialogs(ui, &project, 24.);
                },
                maps,
            );
        h.run();
        (h, viewport)
    }

    #[test]
    fn header_and_row_menus_close_all_versions_of_this_project() {
        for target in ["Open map dialogs (2)", "Show map dialog Torque at 0x10"] {
            let dir = TempDir::new("map-dialog-close-all");
            let (mut h, viewport) = panel(&dir);
            h.get_by_label(target).click_secondary();
            h.run();
            h.get_by_label("Close all map windows").click();
            h.step();
            assert!(h.state().windows.iter().all(|w| !w.open));
            assert!(h.output().viewport_output[&viewport].commands.contains(&ViewportCommand::Close));
        }
    }

    #[test]
    fn a_single_close_from_the_row_menu_only_closes_the_target_version() {
        let dir = TempDir::new("map-dialog-close-one");
        let (mut h, viewport) = panel(&dir);
        h.get_by_label("Show map dialog Stage 1 · Torque at 0x10").click_secondary();
        h.run();
        h.get_by_label("Close map window").click();
        h.step();
        assert!(h.output().viewport_output[&viewport].commands.contains(&ViewportCommand::Close));
        assert!(h.state().windows[0].open);
    }

    #[test]
    fn sibling_actions_target_the_other_viewport_even_for_the_same_map() {
        let dir = TempDir::new("sibling-map-dialog");
        let (mut h, viewport) = panel(&dir);
        let local = h.get_by_label("Show map dialog Torque at 0x10").rect();
        let peer = "Show map dialog Stage 1 · Torque at 0x10";
        assert!(local.bottom() <= h.get_by_label(peer).rect().top());
        for minimized in [true, false] {
            h.input_mut().viewports.entry(viewport).or_default().minimized = Some(minimized);
            h.get_by_label(peer).click();
            h.step();
            let commands = &h.output().viewport_output[&viewport].commands;
            assert_eq!(commands.contains(&ViewportCommand::Minimized(false)), minimized);
            assert!(commands.contains(&ViewportCommand::Focus));
        }
        h.get_by_label("Close map dialog Stage 1 · Torque at 0x10").click();
        h.step();
        assert!(h.output().viewport_output[&viewport].commands.contains(&ViewportCommand::Close));
        assert_eq!(h.state().windows.len(), 1);
        assert!(h.state().windows[0].open && h.state().focus.is_none());
    }
}
