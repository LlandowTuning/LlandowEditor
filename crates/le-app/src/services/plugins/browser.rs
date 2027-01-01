//! Installed plugin browser. The rail and the selected page scroll independently.
use super::*;
use crate::chrome::{icon, semibold};
use crate::services::extensions::{Guarded, Status as ExtensionStatus};
use crate::{kit, theme::pal};
use egui::{Align, Layout, RichText, ScrollArea, Ui, vec2};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Page {
    Auto,
    Item(PluginKey),
    Providers,
    Folder,
}

impl PluginsWindow {
    pub(crate) fn open_account(&mut self) {
        let key = self
            .extensions
            .entries()
            .find(|(_, state)| matches!(state, ExtensionStatus::Running))
            .map(|(info, _)| self.extension_key(info.id))
            .unwrap_or(PluginKey::Native);
        self.open_item(key);
    }

    pub(crate) fn open_item(&mut self, key: PluginKey) {
        self.open = true;
        self.search.clear();
        self.navigate(Page::Item(key));
    }

    fn navigate(&mut self, page: Page) {
        if let Page::Item(PluginKey::Module(path)) = &page {
            let Some(index) = self.manager.found.iter().position(|f| &f.folder == path) else { return };
            self.pick(index);
        } else {
            self.reset_forms();
        }
        self.page = page;
        self.reveal = true;
    }

    pub(super) fn show_window(
        &mut self,
        ctx: &egui::Context,
        grid: Option<&mut HexGrid>,
        project: Option<&Project>,
        account: Option<&mut Guarded>,
    ) -> Option<Definitions> {
        if !self.open {
            return None;
        }
        let mut out = None;
        let bounds = ctx.content_rect();
        let size = (bounds.size() - vec2(32., 32.)).min(vec2(924., 640.));
        let p = pal();
        egui::Window::new("Plugins")
            .id(egui::Id::unique(("plugin-browser", ctx.viewport_id())))
            .title_bar(false)
            .frame(egui::Frame::window(&ctx.global_style()).fill(p.surface).inner_margin(0))
            .default_size(size)
            .default_pos(bounds.center() - size / 2.)
            .min_size([350., 272.])
            .resizable(true)
            .show(ctx, |ui| {
                out = self.content(ui, grid, project, account, false);
            });
        if !self.open {
            self.reset_forms();
        }
        out
    }

    /// Drop pending credential fields when the user leaves the page, as
    /// when closing the standalone window.
    pub(crate) fn leave_page(&mut self) {
        self.reset_forms();
    }

    /// Plugin management is available in the workspace without a document.
    pub(crate) fn show_page(&mut self, ui: &mut Ui, account: Option<&mut Guarded>) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal().surface)).show(ui, |ui| {
            self.content(ui, None, None, account, true);
        });
    }

    fn content(
        &mut self,
        ui: &mut Ui,
        grid: Option<&mut HexGrid>,
        project: Option<&Project>,
        account: Option<&mut Guarded>,
        embedded: bool,
    ) -> Option<Definitions> {
        if !self.manager.scanned {
            self.rescan();
        }
        let items = self.installed(account.as_deref());
        let mut out = None;
        let p = pal();
        self.header(ui, items.len(), !embedded);
        let compact = ui.available_width() < 666.;
        if compact {
            self.picker(ui, &items);
        }
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        ui.horizontal_top(|ui| {
            let height = ui.available_height();
            if !compact {
                let width = (ui.available_width() * 0.29).clamp(222., 276.);
                ui.allocate_ui_with_layout(vec2(width, height), Layout::top_down(Align::Min), |ui| {
                    self.rail(ui, &items);
                });
            }
            let area = ui.available_rect_before_wrap();
            ui.painter().rect_filled(area, egui::CornerRadius { se: 6, ..Default::default() }, p.face);
            ui.painter().vline(area.left(), area.y_range(), (1., p.line));
            let inner = area.shrink2(vec2(14., 12.));
            ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)), |ui| {
                ui.spacing_mut().item_spacing = vec2(6., 9.);
                let mut scroll = ScrollArea::vertical().id_salt("plugin-detail").auto_shrink([false, false]);
                if std::mem::take(&mut self.reveal) {
                    scroll = scroll.vertical_scroll_offset(0.);
                }
                scroll.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let page = self.chosen(&items);
                    ui.push_id(&page, |ui| {
                        out = self.details(ui, &items, &page, grid, project, account);
                    });
                });
            });
            ui.advance_cursor_after_rect(area);
        });
        out
    }

    fn header(&mut self, ui: &mut Ui, count: usize, show_close: bool) {
        let p = pal();
        egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 9)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let compact = ui.available_width() < 458.;
                let (tile, _) = ui.allocate_exact_size(vec2(30., 30.), egui::Sense::hover());
                ui.painter().rect_filled(tile, 6., p.accent);
                kit::glyph(ui, tile.center(), icon::PLUGINS, 17., p.on_accent);
                ui.label(RichText::new("Plugins").font(semibold(18.)));
                if !compact {
                    ui.weak(format!("{count} installed"));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if show_close && kit::icon_button(ui, icon::CLOSE, "Close plugins", true, true).clicked() {
                        self.open = false;
                    }
                    if kit::command(ui, icon::IMPORT, if compact { "Install…" } else { "Install package…" }, true, true).clicked() {
                        self.choose_package();
                    }
                    if kit::icon_button(ui, icon::REFRESH, "Rescan", self.manager.discovery.is_none(), false).clicked() {
                        self.rescan();
                    }
                });
            });
        });
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), (1., p.line));
    }

    fn chosen(&self, items: &[PluginTile]) -> Page {
        match &self.page {
            Page::Auto => {}
            Page::Item(key) if !items.iter().any(|t| &t.key == key) => {}
            page => return page.clone(),
        }
        items.first().map(|t| Page::Item(t.key.clone())).unwrap_or(Page::Folder)
    }

    fn picker(&mut self, ui: &mut Ui, items: &[PluginTile]) {
        let current = self.chosen(items);
        let title = match &current {
            Page::Item(key) => items.iter().find(|t| &t.key == key).map(|t| t.name.as_str()).unwrap_or("Plugins"),
            Page::Providers => "Providers",
            _ => "Plugins folder",
        };
        egui::Frame::new().inner_margin(8).show(ui, |ui| {
            egui::ComboBox::from_id_salt("installed")
                .selected_text(title)
                .width(ui.available_width())
                .truncate()
                .show_ui(ui, |ui| {
                    for item in items {
                        let page = Page::Item(item.key.clone());
                        if ui.selectable_label(current == page, &item.name).clicked() {
                            self.navigate(page);
                        }
                    }
                    self.links(ui, &current);
                })
                .response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Selected plugin"));
        });
    }

    fn links(&mut self, ui: &mut Ui, current: &Page) {
        for (page, mark, label) in [(Page::Providers, icon::LIST, "Providers"), (Page::Folder, icon::FOLDER, "Plugins folder")] {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(22., 24.), egui::Sense::hover());
                kit::glyph(ui, rect.center(), mark, 14., pal().accent);
                if ui.selectable_label(current == &page, label).clicked() {
                    self.navigate(page);
                }
            });
        }
    }

    fn rail(&mut self, ui: &mut Ui, items: &[PluginTile]) {
        let current = self.chosen(items);
        egui::Frame::new().inner_margin(10).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(5., 5.);
            let w = ui.available_width();
            ui.label(RichText::new("Installed plugins").font(semibold(12.)).color(pal().muted));
            if items.len() > 4 || !self.search.is_empty() {
                let search = ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search plugins").desired_width(w));
                search.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search plugins"));
            }
            let search = self.search.trim().to_lowercase();
            ScrollArea::vertical()
                .id_salt("installed")
                .auto_shrink([false, false])
                .max_height((ui.available_height() - 76.).max(55.))
                .show(ui, |ui| {
                    let mut matched = false;
                    for tile in items {
                        if !tile.name.to_lowercase().contains(&search) && !tile.publisher.to_lowercase().contains(&search) {
                            continue;
                        }
                        matched = true;
                        let page = Page::Item(tile.key.clone());
                        if tile.paint(ui, ui.available_width(), false, current == page).clicked() {
                            self.navigate(page);
                        }
                    }
                    if self.manager.discovery.is_some() {
                        ui.weak("Reading the plugins folder…");
                    } else if !matched {
                        ui.weak(if items.is_empty() { "No plugins installed" } else { "No matching plugins" });
                    }
                });
            ui.separator();
            self.links(ui, &current);
        });
    }

    fn details(
        &mut self,
        ui: &mut Ui,
        items: &[PluginTile],
        page: &Page,
        grid: Option<&mut HexGrid>,
        project: Option<&Project>,
        account: Option<&mut Guarded>,
    ) -> Option<Definitions> {
        let p = pal();
        if let Page::Item(key) = page
            && let Some(tile) = items.iter().find(|t| &t.key == key)
        {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::Label::new(RichText::new(format!("{} {}", tile.name, tile.version).trim_end()).font(semibold(17.))).wrap());
                let mark = match tile.indicator {
                    catalog::Indicator::Good => icon::CHECK,
                    catalog::Indicator::Attention => icon::INFO,
                    catalog::Indicator::Neutral => icon::HISTORY,
                };
                kit::chip(ui, mark, tile.status, tile.ink());
            });
            ui.horizontal_wrapped(|ui| {
                if !tile.publisher.is_empty() {
                    ui.weak(format!("by {}", tile.publisher));
                    ui.weak("·");
                }
                ui.weak(key.source()).on_hover_text(key.explanation());
            });
        }
        let mut out = None;
        for (ok, message) in self.note.iter().chain(self.document.note.iter().filter(|_| grid.is_some())) {
            kit::notice(ui, if *ok { icon::CHECK } else { icon::WARNING }, if *ok { p.success() } else { p.warning() }, message);
        }
        let mut grid = grid;
        if self.document.preview.is_some()
            && let Some(grid) = grid.as_deref_mut()
        {
            kit::section(ui, "Review proposed changes", |ui| out = self.document.results_ui(&self.manager, ui, grid, project));
        }
        match page {
            Page::Providers => self.providers_ui(ui),
            Page::Folder | Page::Auto => {
                kit::detail_section(ui, Some(icon::FOLDER), "Plugins folder", |ui| {
                    ui.add(egui::Label::new(RichText::new(self.manager.folder.display().to_string()).monospace()).wrap());
                    if kit::command(ui, icon::FOLDER_OPEN, "Change folder…", false, true).clicked()
                        && let Some(f) =
                            rfd::FileDialog::new().set_title("Plugins folder").set_directory(&self.manager.folder).pick_folder()
                    {
                        self.set_folder(f);
                    }
                    ui.label(
                        "Install a .ltplugin package or add a development folder containing plugin.toml and its .wasm file, then rescan.",
                    );
                });
            }
            Page::Item(PluginKey::Module(path)) => {
                if self.manager.found.get(self.picked).is_some_and(|f| f.folder == *path) {
                    self.module_ui(ui, grid.as_deref(), project);
                }
            }
            Page::Item(key) => self.extension_ui(ui, key, grid.as_deref(), project, account),
        }
        self.document.console_ui(ui);
        out
    }

    fn extension_ui(
        &mut self,
        ui: &mut Ui,
        key: &PluginKey,
        grid: Option<&HexGrid>,
        project: Option<&Project>,
        account: Option<&mut Guarded>,
    ) {
        let ext = self
            .extensions
            .entries()
            .enumerate()
            .find(|(_, (info, _))| self.extension_key(info.id) == *key)
            .map(|(index, (info, status))| (index, info, matches!(status, ExtensionStatus::Running)));
        let running = ext.is_none_or(|(_, _, active)| active);
        if running && let Some(account) = account {
            kit::section(ui, "", |ui| {
                if !account.show_account(ui) {
                    let state = account.state();
                    ui.label(state.message().unwrap_or(state.label()));
                }
            });
        }
        if let Some((index, info, _)) = ext {
            self.extensions.show_controls(ui, index);
            if let PluginKey::Connection(id) = key {
                if let Some(file) = self.connection_file(id) {
                    if ui.link("Remove package…").clicked() {
                        self.package = Some(packages::Action::Remove(Box::new(file.clone())));
                    }
                } else if !self.is_checking() {
                    ui.weak("This package is no longer installed. Restart to finish disconnecting.");
                }
            }
            kit::detail_section(ui, Some(icon::INFO), "About", |ui| {
                ui.label(info.description);
                if running {
                    let services = self.providers().extension_lines();
                    if !services.is_empty() {
                        ui.collapsing("Services", |ui| {
                            for line in services {
                                ui.label(line);
                            }
                        });
                    }
                }
            });
        }
        if running
            && self.detector.is_some()
            && let Some(grid) = grid
        {
            kit::detail_section(ui, Some(icon::FIND_MAPS), "Map detection", |ui| self.detector_ui(ui, grid, project));
        }
    }
}
