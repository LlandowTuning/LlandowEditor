//! The gallery opens the same installed item as the manager's navigation.
//! Plugin tools are a separate optional ribbon with a persistent plugin picker.
use super::*;
use crate::services::plugins::{CommandKey, PluginKey, PluginTile, ToolRibbon};

#[derive(Default, Clone)]
pub(crate) struct Gallery {
    pub items: Vec<PluginTile>,
    pub has_tools: bool,
    pub tools: Vec<ToolRibbon>,
}

pub(super) fn installed(ui: &mut egui::Ui, gallery: &Gallery, out: &mut Vec<Cmd>) {
    let items = &gallery.items;
    if items.is_empty() {
        return;
    }
    group(ui, "Installed plugins", |ui| {
        // Reserve room for management and current-file commands. At very
        // narrow widths the enclosing ribbon has its normal scroll arrows.
        let k = k();
        let room = (ui.clip_rect().width() - 442. * k).max(168. * k);
        let size = ((room / (186. * k)).floor() as usize).clamp(1, 6).min(items.len());
        let pages = items.len().div_ceil(size);
        let width = ((room - size as f32 * 2.) / size as f32).clamp(164. * k, 204. * k);
        let id = ui.scope_id().with("gallery-page");
        let mut page = ui.data(|d| d.get_temp::<usize>(id)).unwrap_or_default().min(pages - 1);
        for item in items.iter().skip(page * size).take(size) {
            if item.paint(ui, width, true, false).clicked() {
                out.push(Cmd::ShowPlugin(item.key.clone()));
            }
        }
        if pages > 1 {
            stack(ui, |ui| {
                for (name, glyph, enabled, next) in [
                    ("Previous plugins", icon::UP, page > 0, page.saturating_sub(1)),
                    ("Next plugins", icon::DOWN, page + 1 < pages, page + 1),
                ] {
                    let (button, r) = flat(ui, Vec2::new(20., 19.5) * k, false, enabled, name);
                    crate::kit::glyph(ui, r.center(), glyph, 10. * k, icon_colour(enabled));
                    if button.on_hover_text(format!("{name}  ·  Page {} of {pages}", page + 1)).clicked() {
                        page = next;
                    }
                }
            });
        }
        ui.data_mut(|d| d.insert_temp(id, page));
    });
}

fn mark(key: Option<&str>) -> char {
    match key {
        Some("find") => icon::FIND,
        Some("chart") => icon::CHART,
        Some("grid") => icon::GRID,
        Some("edit") => icon::EDIT,
        Some("settings") => icon::SETTINGS,
        Some("table") => icon::TABLE,
        Some("calculator") => icon::CALC,
        Some("chip") => icon::CHIP,
        Some("info") => icon::INFO,
        Some("import") => icon::IMPORT,
        Some("save") => icon::SAVE,
        _ => icon::GOTO,
    }
}

pub(super) fn tools(ui: &mut egui::Ui, gallery: &Gallery, selection: bool, out: &mut Vec<Cmd>) {
    let pages = &gallery.tools;
    let id = ui.scope_id().with("tool-provider");
    let selected = ui.data(|d| d.get_temp::<PluginKey>(id));
    let Some(mut tool) = pages.iter().find(|t| Some(&t.key) == selected.as_ref()).or_else(|| pages.first()) else { return };
    group(ui, "Plugin", |ui| {
        ui.vertical(|ui| {
            ui.set_width(190. * k());
            ui.spacing_mut().item_spacing.y = 1.;
            egui::ComboBox::from_id_salt("tool-picker")
                .selected_text(&tool.ribbon.title)
                .width(190. * k())
                .truncate()
                .show_ui(ui, |ui| {
                    for page in pages {
                        if ui
                            .selectable_label(tool.key == page.key, format!("{}  ·  {}", page.ribbon.title, page.name))
                            .on_hover_text(&page.id)
                            .clicked()
                        {
                            tool = page;
                        }
                    }
                })
                .response
                .widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, "Plugin ribbon"));
            ui.add(egui::Label::new(egui::RichText::new(&tool.name).small().color(pal().muted)).truncate());
        });
        if large(
            ui,
            icon::SETTINGS,
            if tool.granted { "Manage" } else { "Set up" },
            "Open this plugin's settings and permissions",
            false,
            true,
        ) {
            out.push(Cmd::ShowPlugin(tool.key.clone()));
        }
    });
    ui.data_mut(|d| d.insert_temp(id, tool.key.clone()));
    for section in &tool.ribbon.groups {
        group(ui, &section.title, |ui| {
            // Keep long group captions inside their own dividers.
            let title = ui.painter().layout_no_wrap(section.title.clone(), FontId::proportional(10. * k()), pal().ink);
            ui.set_min_width(title.size().x + 8.);
            for button in &section.commands {
                let label = button.label.as_deref().unwrap_or(&button.command);
                let scope = if selection { "selection" } else { "whole file" };
                let tip = if tool.granted {
                    format!("{}  ·  {label}\nTarget: {scope}. Review proposed changes before applying.", tool.name)
                } else {
                    format!("Open {} to enable it or complete setup before running {label}", tool.name)
                };
                if large(ui, mark(button.icon.as_deref()), label, &tip, false, true) {
                    out.push(Cmd::PluginTool(CommandKey { id: tool.id.clone(), hash: tool.hash.clone(), command: button.command.clone() }));
                }
            }
        });
    }
}
