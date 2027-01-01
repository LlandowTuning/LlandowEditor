//! Filtering changes the visible row indices only. Selection always belongs
//! to the original proposal, including when two maps share a name or address.
use eframe::egui::{self, RichText};
use egui_extras::{Column, TableBuilder};
use le_core::maps::MapDef;

fn matching(maps: &[MapDef], search: &str) -> Vec<usize> {
    let query = search.to_lowercase();
    let hex = query.strip_prefix("0x").unwrap_or(&query);
    let address = !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit());
    let size = query.replace('x', "×").replace(' ', "");
    let dimensions = size.starts_with(|c: char| c.is_ascii_digit());
    maps.iter()
        .enumerate()
        .filter_map(|(i, m)| {
            let matched = (address && format!("{:08x}", m.address).contains(hex))
                || (dimensions && m.size_text().contains(&size))
                || [&m.name, &m.folder, &m.symbol].iter().any(|s| s.to_lowercase().contains(&query));
            matched.then_some(i)
        })
        .collect()
}

pub(crate) fn show(ui: &mut egui::Ui, maps: &[MapDef], selected: &mut [bool], search: &mut String, height: f32) {
    debug_assert_eq!(maps.len(), selected.len());
    rows(ui, maps, Some(selected), search, height);
}

pub(crate) fn preview(ui: &mut egui::Ui, maps: &[MapDef], search: &mut String, height: f32) {
    rows(ui, maps, None, search, height);
}

fn rows(ui: &mut egui::Ui, maps: &[MapDef], mut choices: Option<&mut [bool]>, search: &mut String, height: f32) {
    let top = ui.cursor().top();
    let width = ui.available_width();
    let (indices, count, changed) = ui
        .horizontal_wrapped(|ui| {
            let label = ui.label("Search maps");
            let reserve = if choices.is_some() && width >= 490. { 310. } else { 110. };
            let field = egui::TextEdit::singleline(search)
                .hint_text("Name, address or size")
                .desired_width((ui.available_width() - reserve).max(56.));
            let changed = ui.add(field).labelled_by(label.id).changed();
            // The usual unfiltered view touches only rows in the viewport.
            let query = search.trim();
            let indices = (!query.is_empty()).then(|| matching(maps, query));
            let count = indices.as_ref().map_or(maps.len(), Vec::len);
            if let Some(selected) = choices.as_deref_mut() {
                for (label, value, tip) in [
                    ("Select all", true, "Select every map matching the search"),
                    ("Clear", false, "Deselect every map matching the search"),
                ] {
                    if ui.add_enabled(count > 0, egui::Button::new(label)).on_hover_text(tip).clicked() {
                        if let Some(indices) = &indices {
                            for &i in indices {
                                selected[i] = value;
                            }
                        } else {
                            selected.fill(value);
                        }
                    }
                }
            }
            ui.add(egui::Label::new(RichText::new(format!("{count} shown")).weak()).extend());
            (indices, count, changed)
        })
        .inner;

    if count == 0 {
        ui.weak("No matching maps.");
        return;
    }
    let row_height = ui.text_style_height(&egui::TextStyle::Body).max(ui.spacing().interact_size.y);
    let header = row_height + 4. + ui.visuals().table.header_stroke.width;
    let body_height = (height - (ui.cursor().top() - top) - header - ui.spacing().item_spacing.y).max(0.);
    let size = width >= 280.;
    let storage = width >= 466.;
    let folder = width >= 650.;
    let mut table = TableBuilder::new(ui)
        .id_salt(("detected-maps", size, storage, folder))
        .cell_margin(egui::Margin::symmetric(5, 2))
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .striped(true)
        .auto_shrink([false, false])
        .min_scrolled_height(0.)
        .max_scroll_height(body_height);
    if choices.is_some() {
        table = table.column(Column::exact(19.));
    }
    table = table.column(Column::exact(80.)).column(Column::remainder().clip(true));
    if folder {
        table = table.column(Column::exact(width * 0.22));
    }
    if size {
        table = table.column(Column::exact(68.));
    }
    if storage {
        table = table.column(Column::exact(104.));
    }
    if changed {
        table = table.vertical_scroll_offset(0.);
    }
    table
        .header(row_height, |mut row| {
            if choices.is_some() {
                row.col(|_| {});
            }
            row.col(|ui| {
                ui.strong("Address");
            });
            row.col(|ui| {
                ui.strong("Map");
            });
            if folder {
                row.col(|ui| {
                    ui.strong("Folder");
                });
            }
            if size {
                row.col(|ui| {
                    ui.strong("Size");
                });
            }
            if storage {
                row.col(|ui| {
                    ui.strong("Storage");
                });
            }
        })
        .body(|body| {
            body.rows(row_height, count, |mut row| {
                let index = row.index();
                let i = indices.as_ref().map_or(index, |rows| rows[index]);
                let map = &maps[i];
                let address = format!("{:08X}", map.address);
                let name = if map.name.is_empty() { "Unnamed map" } else { &map.name };
                if let Some(selected) = choices.as_deref_mut() {
                    row.col(|ui| {
                        let check = ui.checkbox(&mut selected[i], "");
                        let label = format!("Select {name} at {address}");
                        check.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, selected[i], &label));
                    });
                }
                row.col(|ui| {
                    ui.add(egui::Label::new(RichText::new(&address).monospace()).truncate());
                });
                row.col(|ui| {
                    let label = egui::Label::new(name).truncate().sense(if choices.is_some() {
                        egui::Sense::click()
                    } else {
                        egui::Sense::hover()
                    });
                    let path = if map.folder.is_empty() { name.to_owned() } else { format!("{}/{name}", map.folder) };
                    let mut tip = format!("{path}\n{address}  ·  {}  ·  {}", map.size_text(), map.storage.label());
                    tip.push('\n');
                    tip.push_str(&super::review_scan::summary(map));
                    if ui.add(label).on_hover_text(tip).clicked()
                        && let Some(selected) = choices.as_deref_mut()
                    {
                        selected[i] = !selected[i];
                    }
                });
                if folder {
                    row.col(|ui| {
                        ui.add(egui::Label::new(&map.folder).truncate());
                    });
                }
                if size {
                    row.col(|ui| {
                        ui.add(egui::Label::new(map.size_text()).truncate());
                    });
                }
                if storage {
                    row.col(|ui| {
                        ui.add(egui::Label::new(map.storage.label()).truncate());
                    });
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use le_core::DataMode;

    fn candidates() -> Vec<MapDef> {
        let mut maps = vec![
            MapDef::new("Torque", "flash", 0x1a8, 12, 8, DataMode::U16HiLo),
            MapDef::new("Boost", "flash", 0x300, 6, 4, DataMode::U8),
            MapDef::new("Torque", "flash", 0x590, 12, 8, DataMode::U16LoHi),
        ];
        maps[1].folder = "Air".into();
        maps[1].symbol = "LDR".into();
        maps
    }

    #[test]
    fn search_understands_addresses_sizes_and_names() {
        let maps = candidates();
        for query in ["0x1A8", "000001a8"] {
            assert_eq!(matching(&maps, query), [0]);
        }
        for query in ["air", "Ldr", "boost"] {
            assert_eq!(matching(&maps, query), [1]);
        }
        for query in ["TORQUE", "12 x 8", "12×8"] {
            assert_eq!(matching(&maps, query), [0, 2]);
        }
    }

    #[test]
    fn bulk_selection_includes_maps_beyond_the_visible_rows() {
        let maps: Vec<_> = (0..512).map(|i| MapDef::new("Candidate", "flash", i, 1, 1, DataMode::U8)).collect();
        let mut h = Harness::builder().with_size([640., 360.]).with_context_setup(crate::theme::apply).build_ui_state(
            move |ui, (selected, search): &mut (Vec<bool>, String)| show(ui, &maps, selected, search, 304.),
            (vec![false; 512], String::new()),
        );
        h.run();
        h.get_by_label("Select Candidate at 00000000");
        assert!(h.query_by_label("Select Candidate at 000001FF").is_none());
        h.get_by_label("Select all").click();
        h.run();
        assert!(h.state().0.iter().all(|v| *v));
        h.state_mut().1 = "0x1ff".into();
        h.run();
        h.get_by_label("Select Candidate at 000001FF");
        h.get_by_label("Clear").click();
        h.run();
        assert!(h.state().0[..511].iter().all(|v| *v));
        assert!(!h.state().0[511]);
    }

    #[test]
    fn selecting_filtered_rows_leaves_hidden_maps_alone_at_both_widths() {
        for width in [340., 820.] {
            let maps = candidates();
            let mut h = Harness::builder().with_size([width, 360.]).with_context_setup(crate::theme::apply).build_ui_state(
                move |ui, (selected, search): &mut (Vec<bool>, String)| show(ui, &maps, selected, search, 304.),
                (vec![false, true, false], String::from("torque")),
            );
            h.run();
            assert!(h.query_by_label("Select Boost at 00000300").is_none());
            h.get_by_label("Select Torque at 00000590").click();
            h.run();
            assert_eq!(h.state().0, [false, true, true]);
            h.get_by_label("Select all").click();
            h.run();
            assert_eq!(h.state().0, [true, true, true]);
            h.get_by_label("Clear").click();
            h.run();
            assert_eq!(h.state().0, [false, true, false]);
            h.state_mut().1.clear();
            h.run();
            h.get_by_label("Select Boost at 00000300");
            assert_eq!(h.state().0, [false, true, false]);
        }
    }
}
