//! Channel IDs are scoped to a publisher. Names and symbols are for display.
use super::*;

fn candidates<'a>(log: &'a Log, hint: &ChannelHint, unit: &str) -> Vec<&'a Channel> {
    if hint.channel_id.trim().is_empty() || unit.trim().is_empty() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    let mut counts = HashMap::new();
    for c in &log.channels {
        if c.id != hint.channel_id
            || (!hint.source.is_empty() && c.source != hint.source)
            || c.unit.trim().is_empty()
            || conversion(&c.unit, unit).is_none()
        {
            continue;
        }
        *counts.entry((&c.source, &c.unit)).or_insert(0usize) += 1;
        matches.push(c);
    }
    // Even a manual choice cannot distinguish duplicate source / ID / unit keys.
    matches.retain(|c| counts[&(&c.source, &c.unit)] == 1);
    matches
}

pub(super) fn show(ui: &mut Ui, m: &mut MapView, log: &Log) {
    let map = &m.map;
    for (i, (role, unit, key)) in
        [("X", &map.x.unit, &mut m.bind.x), ("Y", &map.y.unit, &mut m.bind.y), ("Measured", &map.unit, &mut m.bind.measured)]
            .into_iter()
            .enumerate()
    {
        let Some(hint) = &map.hints[i] else { continue };
        if !key.is_empty() || hint.channel_id.trim().is_empty() || (i == 0 && map.x.values.len() < 2) || (i == 1 && map.y.values.len() < 2)
        {
            continue;
        }
        let options = candidates(log, hint, unit);
        let option = |ui: &mut Ui, c: &Channel| {
            ui.button(format!("Use {role} · {} / {} ({})", c.source, c.id, c.unit))
                .on_hover_text(format!("{} · {} → {unit}", c.name, hint.symbol))
                .clicked()
        };
        match options.as_slice() {
            [] => {
                ui.weak(format!("{role} · {} has no unique match in compatible units", hint.channel_id));
            }
            [c] => {
                if option(ui, c) {
                    *key = signal_id(c);
                }
            }
            _ => {
                ui.menu_button(format!("Choose source for {role} · {}", hint.channel_id), |ui| {
                    for c in &options {
                        if option(ui, c) {
                            *key = signal_id(c);
                            ui.close();
                        }
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn hints_never_bind_automatically_and_duplicate_labels_require_a_source() {
        let (mut log, mut map) = demo::example();
        let mut second = log.channels[0].clone();
        second.source = "ECU".into();
        log.channels.push(second.clone());
        let mut hint = ChannelHint { channel_id: "rpm".into(), ..Default::default() };
        assert!(candidates(&log, &hint, "kPa").is_empty());
        assert!(candidates(&log, &hint, "").is_empty());
        assert_eq!(candidates(&log, &hint, "rpm").len(), 2);
        map.hints[0] = Some(hint.clone());
        let m = MapView::new(map, true, &Preferences::default());
        let mut h = Harness::builder().build_ui_state(|ui, (m, log): &mut (MapView, Log)| show(ui, m, log), (m, log));
        h.run();
        assert!(h.state().0.bind.x.is_empty());
        h.get_by_label("Choose source for X · rpm").click();
        h.run();
        h.get_by_label("Use X · ECU / rpm (rpm)").click();
        h.run();
        assert_eq!(h.state().0.bind.x, signal_id(&second));
        let log = &mut h.state_mut().1;
        hint.source = second.source.clone();
        assert_eq!(candidates(log, &hint, "rpm"), [&second]);
        log.channels.push(second);
        assert!(candidates(log, &hint, "rpm").is_empty());
    }
}
