//! Read-only details of an explicit identification of the active working image.
use crate::services::ident;
use eframe::egui;
use le_services::identify::Outcome;
use serde_json::Value;

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().filter(|s| !s.is_empty()).unwrap_or("")
}

fn ecu_line(ecu: &Value) -> String {
    let mut words = Vec::new();
    for key in ["manufacturer", "type", "family", "variant", "unitType", "vehicleMake", "processor"] {
        let value = text(ecu, key);
        if !value.is_empty() && !words.contains(&value) {
            words.push(value);
        }
    }
    words.join(" · ")
}

pub(super) fn has_tables(answer: &Outcome) -> bool {
    ident::reply(answer).is_some_and(|v| v["tables"].is_object() || v["mapSetStates"]["tables"].is_string())
}

fn field(row: &Value, key: &str) -> String {
    match &row[key] {
        Value::Number(n) if matches!(key, "address" | "maskAddress") => n.as_u64().map(|v| format!("0x{v:X}")).unwrap_or_default(),
        Value::Number(n) => n.to_string(),
        Value::String(s) if !s.is_empty() => s.clone(),
        Value::Bool(b) => b.to_string(),
        _ => "—".to_owned(),
    }
}

pub(super) fn table_rows(ui: &mut egui::Ui, answer: &Outcome, height: f32) {
    let Some(raw) = ident::reply(answer) else { return };
    let tables = &raw["tables"];
    let state = tables["state"].as_str().or_else(|| raw["mapSetStates"]["tables"].as_str());
    if state != Some("ready") {
        ui.label(if state == Some("not-built") {
            "DTC tables are not yet supported for this service."
        } else {
            "DTC table unavailable. Retry identification to request the table again."
        });
        return;
    }
    ready_table(ui, tables, height);
}

pub(in crate::services::plugins) fn ready_table(ui: &mut egui::Ui, tables: &Value, height: f32) {
    let maps = tables["maps"].as_array().map_or(&[][..], Vec::as_slice);
    let dtcs = tables["dtcs"].as_array().map_or(&[][..], Vec::as_slice);
    ui.strong(format!("{} tables · {} diagnostic codes (read-only)", maps.len(), dtcs.len()));
    if maps.is_empty() && dtcs.is_empty() {
        ui.label("No DTC tables or codes were found in this image.");
        return;
    }
    ui.weak("A dash means the service did not supply that field.");
    let columns = [
        ("Code", "code"),
        ("Group", "group"),
        ("State", "state"),
        ("Address", "address"),
        ("Length", "length"),
        ("Source", "source"),
        ("Row", "row"),
        ("Mask address", "maskAddress"),
    ];
    let limit = (height * 0.35).clamp(116., 420.);
    let row_height = ui.text_style_height(&egui::TextStyle::Body).max(20.);
    if !maps.is_empty() {
        ui.collapsing("Table locations", |ui| {
            egui::ScrollArea::vertical().id_salt("table-locations").max_height(96.).show_rows(ui, row_height, maps.len(), |ui, rows| {
                for i in rows {
                    let row = &maps[i];
                    let summary = format!(
                        "{} · {} · {} × {} · {} · {} · {}",
                        field(row, "name"),
                        field(row, "address"),
                        field(row, "columns"),
                        field(row, "rows"),
                        field(row, "storage"),
                        field(row, "source"),
                        field(row, "code")
                    );
                    ui.add(egui::Label::new(&summary).truncate()).on_hover_text(summary);
                }
            });
        });
    }
    if dtcs.is_empty() {
        return;
    }
    egui::ScrollArea::horizontal().id_salt("codes-scroll").show(ui, |ui| {
        ui.set_min_width(844.);
        let mut table =
            egui_extras::TableBuilder::new(ui).id_salt("diagnostic-rows").striped(true).min_scrolled_height(0.).max_scroll_height(limit);
        for width in [72., 125., 78., 100., 60., 130., 54., 108.] {
            table = table.column(egui_extras::Column::exact(width).clip(true));
        }
        table
            .header(row_height, |mut row| {
                for (label, _) in columns {
                    row.col(|ui| {
                        ui.strong(label);
                    });
                }
            })
            .body(|body| {
                body.rows(row_height, dtcs.len(), |mut row| {
                    let record = &dtcs[row.index()];
                    for (_, key) in columns {
                        let value = field(record, key);
                        row.col(|ui| {
                            ui.add(egui::Label::new(&value).truncate()).on_hover_text(value);
                        });
                    }
                });
            });
    });
}

/// Return true when any result needs a fresh, separately approved request.
pub(super) fn show(ui: &mut egui::Ui, answer: &Outcome, height: f32) -> bool {
    let Some(raw) = ident::reply(answer) else {
        if let Outcome::Unavailable { detail } = answer {
            ui.label(format!("ECU identification unavailable. {detail}"));
        }
        return true;
    };
    let mut retry = false;
    egui::ScrollArea::vertical().id_salt("identity-map-review").max_height((height * 0.24).max(88.)).show(ui, |ui| {
        let ecu = &raw["ecu"];
        let line = ecu_line(ecu);
        if !line.is_empty() {
            ui.strong(line);
        }
        ui.label(ident::describe(answer));
        if let Some(ids) = ecu["identifiers"].as_array() {
            let parts: Vec<_> = ids
                .iter()
                .filter_map(|id| {
                    let value = text(id, "value");
                    (!value.is_empty()).then(|| format!("{} {value}", text(id, "kind")))
                })
                .collect();
            if !parts.is_empty() {
                ui.label(parts.join(" · "));
            }
        }
        for read in ecu["recognised"].as_array().into_iter().flatten() {
            let description = ecu_line(read);
            if !description.is_empty() {
                ui.weak(description);
            }
        }
        for (key, label) in [("identified", "Confirmed maps"), ("possible", "Potential maps"), ("tables", "Tables")] {
            match raw["mapSetStates"][key].as_str() {
                Some("not-built") => {
                    ui.weak(format!("{label} are not yet supported."));
                }
                Some("ready") | None => {}
                Some(_) => {
                    retry = true;
                    ui.colored_label(ui.visuals().warn_fg_color, format!("{label} unavailable. Retry to check again."));
                }
            }
        }
    });
    retry || raw["mapStatus"].is_string() || raw["potentialMapStatus"].is_string()
}
