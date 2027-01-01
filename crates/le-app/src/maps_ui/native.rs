//! A separate OS window per open map. Render synchronously against the owning
//! draft so table edits use the exact same image, journal and undo stack as hex.
use super::*;
use crate::app::placing::show_native;
use egui::{ViewportBuilder, ViewportCommand, ViewportId, vec2};

#[derive(Clone)]
pub(crate) struct SiblingDialog {
    pub(super) pack_id: String,
    pub(super) map_id: String,
    pub(super) version: String,
    pub(super) viewport: ViewportId,
    pub(super) colour: crate::chrome::WindowColour,
    pub(super) focused: bool,
}

impl MapsUi {
    /// Only this version owns these dialogs. Closing the editor stops its UI
    /// passes, so a Close event alone might never reach the native child.
    pub(crate) fn close_editor_maps(&mut self, ctx: &egui::Context) {
        if self.windows.is_empty() {
            return;
        }
        for window in self.windows.drain(..) {
            if let Some(id) = window.native {
                ctx.send_viewport_cmd_to(id, ViewportCommand::Visible(false));
                ctx.send_viewport_cmd_to(id, ViewportCommand::Close);
            }
        }
        self.focus = None;
        self.last_table = None;
        self.rects.clear();
        self.analyser.close_maps();
        ctx.request_repaint();
    }

    /// The list also includes dialogs belonging to other open versions of
    /// this project. Their editors remain alive to handle normal close events.
    pub(super) fn close_all_map_windows(&mut self, ctx: &egui::Context) {
        self.close_editor_maps(ctx);
        for peer in &self.sibling_dialogs {
            ctx.send_viewport_cmd_to(peer.viewport, ViewportCommand::Close);
        }
    }

    pub(crate) fn desktop_dialogs(&self, version: &str) -> Vec<SiblingDialog> {
        self.windows
            .iter()
            .filter(|w| w.open)
            .filter_map(|w| {
                Some(SiblingDialog {
                    viewport: w.native?,
                    colour: self.window_colour,
                    pack_id: w.pack_id.clone(),
                    map_id: w.map_id.clone(),
                    version: version.to_owned(),
                    focused: self.focus == Some(w.serial),
                })
            })
            .collect()
    }
}

fn dialog_id(owner: ViewportId, win: &MapWindow) -> ViewportId {
    ViewportId::from_hash_of(("map-dialog", owner, win.serial, &win.pack_id, &win.map_id))
}

pub(super) fn show(
    ctx: &egui::Context,
    map: &MapDef,
    win: &mut MapWindow,
    grid: &mut HexGrid,
    project: &Project,
    near: &window::Neighbours,
    checkpoints: &mut checkpoint::Checkpoints,
    following: bool,
) -> bool {
    let id = win.native.unwrap_or_else(|| dialog_id(ctx.viewport_id(), win));
    win.native = Some(id);
    let version = project.version(&project.versions().working_base_version_id).map_or("", |v| v.name.as_str());
    let title = format!("{}  —  {}  ·  {}", map.name, project.manifest().name, version);
    let builder = if following {
        ViewportBuilder::default().with_title(format!("Following · {title}")).with_active(false)
    } else {
        ViewportBuilder::default().with_title(title)
    };
    let single = map.cells() == 1;
    let (desired, minimum) = if single {
        let width = window::single_width(ctx, map);
        (vec2(width, 220. + description::room(map, win, width)), vec2(360., 160.))
    } else {
        let size = win.size.unwrap_or_else(|| window::default_size(ctx, map, win, &grid.image));
        // Measuring the table can visit many cells. The OS owns subsequent resizes.
        win.size = Some(size);
        (size, vec2(420., 250.))
    };
    let mut focused = false;
    show_native(ctx, id, builder, desired, minimum, |ui, _| {
        if ui.input(|i| i.viewport().close_requested()) {
            win.open = false;
            return;
        }
        if std::mem::take(&mut win.raise) {
            if ui.input(|i| i.viewport().minimized == Some(true)) {
                ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(false));
            }
            ui.ctx().send_viewport_cmd(ViewportCommand::Focus);
        }
        focused = ui.input(|i| i.focused);
        crate::help::key_in_own_window(ui.ctx(), crate::help::PageId::MapWindow);
        // The wheel shortcuts act only over the map's window.
        win.rect = Some(ui.ctx().content_rect());
        let frame = egui::Frame::new().fill(ui.visuals().window_fill());
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            let mut draw = |ui: &mut Ui| {
                window::map_window(ui, map, win, grid, focused, project, near, checkpoints);
            };
            if single {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, draw);
            } else {
                draw(ui);
            }
        });
    });
    focused
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_maps_have_independent_desktop_windows_for_each_version() {
        let mut map = MapWindow::new("pack", "a");
        let owner = ViewportId::from_hash_of("original");
        let id = dialog_id(owner, &map);
        assert_ne!(id, dialog_id(ViewportId::from_hash_of("draft"), &map));
        map.native = Some(id);
        map.move_to("b", 2, &Default::default());
        assert_eq!(map.native, Some(id));
        assert_ne!(id, dialog_id(owner, &map));
        let mut maps = MapsUi::new();
        maps.focus = Some(map.serial);
        maps.windows.push(map);
        let peers = maps.desktop_dialogs("Stage 1");
        assert_eq!(peers.len(), 1);
        assert!(peers[0].focused);
        assert_eq!(peers[0].version, "Stage 1");
        assert_eq!(peers[0].map_id, "b");
        assert_eq!(peers[0].viewport, id);
        maps.windows[0].open = false;
        assert!(maps.desktop_dialogs("Stage 1").is_empty());
    }
}
