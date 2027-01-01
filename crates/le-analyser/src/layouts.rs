//! Saved layouts retain the unit even when several channels share an ID.
use super::*;

/// One saved trace: which channel, and the unit it had.
#[derive(Clone, Serialize, Deserialize)]
pub struct Trace {
    pub source: String,
    pub id: String,
    pub unit: String,
}

impl From<&Channel> for Trace {
    fn from(ch: &Channel) -> Self {
        Self { source: ch.source.clone(), id: ch.id.clone(), unit: ch.unit.clone() }
    }
}

impl Trace {
    pub(crate) fn label(&self) -> String {
        format!("{} / {} ({})", self.source, self.id, self.unit)
    }
    pub(crate) fn matches(&self, ch: &Channel) -> bool {
        ch.source == self.source && ch.id == self.id && ch.unit == self.unit
    }
}

pub struct Resolve {
    name: String,
    rows: Vec<(Trace, Vec<usize>, Option<usize>)>,
}

impl Resolve {
    pub fn new(name: &str, ids: &[Trace], log: &Log) -> Self {
        let rows = ids
            .iter()
            .cloned()
            .map(|trace| {
                let choices: Vec<_> = log.channels.iter().enumerate().filter_map(|(i, c)| trace.matches(c).then_some(i)).collect();
                let selection = match choices.as_slice() {
                    [i] => Some(*i),
                    _ => None,
                };
                (trace, choices, selection)
            })
            .collect();
        Self { name: name.into(), rows }
    }
}

impl App {
    pub fn resolve_layout(&mut self, ctx: &egui::Context) {
        let Some(draft) = &mut self.pending_layout else { return };
        let missing = draft.rows.iter().filter(|r| r.1.is_empty()).count();
        let mut apply = draft.rows.iter().all(|(_, c, _)| c.len() == 1);
        let mut open = true;
        let mut cancel = false;
        if !apply {
            egui::Window::new("Choose saved traces").open(&mut open).collapsible(false).show(ctx, |ui| {
                ui.label(format!("Layout {} · {missing} unavailable", draft.name));
                egui::ScrollArea::vertical().max_height(280.).show(ui, |ui| {
                    for (n, (trace, choices, selected)) in draft.rows.iter_mut().enumerate() {
                        if choices.is_empty() {
                            ui.colored_label(ui::warning(), format!("Unavailable · {}", trace.label()));
                        } else if choices.len() > 1 {
                            ui.label(trace.label());
                            let label = |i: usize| {
                                let c = &self.log.channels[i];
                                format!("#{} · {} ({})", i + 1, c.name, c.unit)
                            };
                            egui::ComboBox::from_id_salt(("choose trace", n))
                                .selected_text(selected.map_or_else(|| "Choose a channel".to_owned(), label))
                                .show_ui(ui, |ui| {
                                    for &i in choices.iter() {
                                        ui.selectable_value(selected, Some(i), label(i));
                                    }
                                });
                        }
                    }
                });
                let ready = draft.rows.iter().all(|r| r.1.is_empty() || r.2.is_some());
                apply = ui.add_enabled(ready && missing < draft.rows.len(), egui::Button::new("Load available traces")).clicked();
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        }
        if apply {
            self.visible.clear();
            for i in draft.rows.iter().filter_map(|r| r.2) {
                if !self.visible.contains(&i) {
                    self.visible.push(i);
                }
            }
            self.layout = draft.name.clone();
            self.status = format!("Loaded {} · {missing} unavailable", draft.name);
        }
        if apply || !open || cancel {
            self.pending_layout = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_order_tracks_units_and_missing_or_duplicate_channels_require_review() {
        let ch = |unit: &str| Channel { source: "ECU".into(), id: "p".into(), unit: unit.into(), ..Default::default() };
        let mut prefs = Preferences::default();
        prefs.layouts.insert("pressure".into(), vec![Trace::from(&ch("bar")), Trace::from(&ch("kPa")), Trace::from(&ch("psi"))]);
        let saved = serde_json::to_string(&prefs).unwrap();
        let loaded: Preferences = serde_json::from_str(&saved).unwrap();
        let ids = &loaded.layouts["pressure"];
        for mut channels in [vec![ch("bar"), ch("kPa")], vec![ch("kPa"), ch("bar")]] {
            let mut log = Log { channels: std::mem::take(&mut channels), ..Default::default() };
            let d = Resolve::new("pressure", ids, &log);
            assert_eq!(log.channels[d.rows[0].2.unwrap()].unit, "bar");
            assert_eq!(log.channels[d.rows[1].2.unwrap()].unit, "kPa");
            assert!(d.rows[2].1.is_empty());
            log.channels.push(ch("bar"));
            assert_eq!(Resolve::new("pressure", ids, &log).rows[0].2, None);
        }
    }

    #[test]
    fn preferences_whose_layouts_lack_the_unit_are_not_read() {
        let old = r#"{"layouts":{"pressure":["3:ECUp"]}}"#;
        assert!(serde_json::from_str::<Preferences>(old).is_err());
        let current = r#"{"layouts":{"pressure":[{"source":"ECU","id":"p","unit":"bar"}]}}"#;
        assert_eq!(serde_json::from_str::<Preferences>(current).unwrap().layouts["pressure"].len(), 1);
    }
}
