//! Read-only adaptation snapshots. The two slots live with the analyser
//! session across recording changes. A value comes only from a selected
//! recorded channel, never from the map estimate or the error calculation.
use super::*;

#[derive(Clone, Default)]
struct Panel {
    channel: String,
    slots: [Option<Arc<Grid>>; 2],
    problem: String,
}
#[derive(Clone, Copy)]
struct Observation {
    value: f64,
    time: f64,
    count: usize,
}

struct Grid {
    recording: String,
    name: String,
    map: MapSnapshot,
    interval: (f64, f64),
    start_utc: Option<f64>,
    channel: (String, String, String),
    cells: Vec<Option<Observation>>,
}

impl Grid {
    fn freeze(view: &MapView, log: &Log, key: &str) -> Result<Self, String> {
        let ch = find(log, key).ok_or("Choose a recorded learned channel.")?;
        if ch.unit.trim().is_empty() || !ch.states.is_empty() || crate::derived::unverified(ch) || ch.source.starts_with("Calculated") {
            return Err("Choose a recorded numeric adaptation channel with a labelled unit.".into());
        }
        let mut binding = view.bind.clone();
        binding.measured.clear();
        binding.target.clear();
        let inputs = binding.inputs(&view.map, log)?;
        let interval = view.window.unwrap_or((0., log.duration()));
        let mut cells = vec![None::<Observation>; view.map.values.len()];
        for (i, s) in ch.samples.iter().enumerate() {
            if s.t < interval.0 || s.t > interval.1 || ch.samples.get(i + 1).is_some_and(|n| n.t == s.t) {
                continue;
            }
            let Some(value) = s.number().filter(|v| v.is_finite()) else { continue };
            let Some(p) = inputs.point(s.t) else { continue };
            let j = p.row.round() as usize * view.map.x.values.len() + p.col.round() as usize;
            let count = cells[j].map_or(1, |v| v.count + 1);
            cells[j] = Some(Observation { value, time: s.t, count });
        }
        if cells.iter().all(Option::is_none) {
            return Err("No observed learned values at valid coordinates in this interval.".into());
        }
        Ok(Self {
            recording: crate::derived::recording_key(log),
            name: log.name.clone(),
            map: view.map.clone(),
            interval,
            start_utc: log.start_utc,
            channel: (ch.source.clone(), ch.id.clone(), ch.unit.clone()),
            cells,
        })
    }
    fn compatible(&self, b: &Self) -> Result<(f64, f64), &'static str> {
        if self.map.name != b.map.name || self.map.quantity_ids != b.map.quantity_ids || self.map.x != b.map.x || self.map.y != b.map.y {
            return Err("The map or physical coordinates differ. Freeze snapshots on the same grid.");
        }
        if self.channel.0 != b.channel.0 || self.channel.1 != b.channel.1 {
            return Err("The learned channels differ.");
        }
        conversion(&b.channel.2, &self.channel.2).ok_or("Incompatible adaptation units.")
    }
    fn description(&self) -> String {
        format!(
            "{} · {} / {} · {} · {} / {} [{}] · {:.3}–{:.3} s · {}/{} cells",
            self.name,
            self.map.project,
            self.map.version,
            self.map.name,
            self.channel.0,
            self.channel.1,
            self.channel.2,
            self.interval.0,
            self.interval.1,
            self.cells.iter().flatten().count(),
            self.cells.len()
        )
    }
}

pub(super) fn panel(ui: &mut Ui, m: &MapView, log: &Log) {
    let id = egui::Id::unique("learned-snapshot-session");
    let mut panel = ui.data_mut(|d| d.get_temp::<Panel>(id)).unwrap_or_default();
    ui.weak("Select an actual recorded adaptation channel. Each slot keeps the last observed reading per nearest cell for this session, including across log changes. No inferred values or writes.");
    ui.horizontal_wrapped(|ui| {
        choose(ui, "Learned channel", log, &mut panel.channel);
    });
    for (i, slot) in panel.slots.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            ui.horizontal_wrapped(|ui| {
                let name = if i == 0 { "A" } else { "B" };
                if ui.button(format!("Freeze {name}")).clicked() {
                    match Grid::freeze(m, log, &panel.channel) {
                        Ok(g) => {
                            *slot = Some(Arc::new(g));
                            panel.problem.clear();
                        }
                        Err(e) => panel.problem = e,
                    }
                }
                if let Some(g) = slot.as_ref() {
                    ui.label(g.description()).on_hover_text(format!(
                        "Recording SHA-256 {}\nMap revision {}\nUTC origin {:?}",
                        g.recording, g.map.revision, g.start_utc
                    ));
                    if ui.small_button("Clear").clicked() {
                        *slot = None;
                    }
                }
            })
        });
    }
    if !panel.problem.is_empty() {
        ui.colored_label(warning(), &panel.problem);
    }
    if let [Some(a), Some(b)] = &panel.slots {
        match a.compatible(b) {
            Err(msg) => {
                ui.colored_label(warning(), msg);
            }
            Ok((mul, add)) => {
                let nx = a.map.x.values.len();
                ui.label(format!(
                    "X [{}]    Y [{}]    A / B [{}]    B − A [{}]    ·    hover for time and count",
                    a.map.x.unit,
                    a.map.y.unit,
                    a.channel.2,
                    difference_unit(&a.channel.2)
                ));
                egui::ScrollArea::vertical().id_salt("learned-values").max_height(215.).show_rows(ui, 21., a.cells.len(), |ui, range| {
                    for i in range {
                        let (l, r) = (a.cells[i], b.cells[i]);
                        let fmt = |v: Option<f64>| v.map_or_else(|| "—".into(), |v| format!("{v:.4}"));
                        let a1 = l.map(|v| v.value);
                        let b1 = r.map(|v| v.value * mul + add);
                        let detail = |v: Option<Observation>| {
                            v.map_or_else(|| "Missing".into(), |s| format!("{:.3} s · {} readings", s.time, s.count))
                        };
                        ui.monospace(format!(
                            "{:>9}  {:>9}  {:>12}  {:>12}  {:>12}",
                            a.map.x.values[i % nx],
                            a.map.y.values[i / nx],
                            fmt(a1),
                            fmt(b1),
                            fmt(a1.zip(b1).map(|(x, y)| y - x))
                        ))
                        .on_hover_text(format!("A {}\nB {}", detail(l), detail(r)));
                    }
                });
            }
        }
    }
    ui.data_mut(|d| d.insert_temp(id, panel));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_keeps_last_readings_missing_cells_and_refuses_other_grids() {
        let (log, map) = demo::example();
        let mut v = MapView::new(map, true, &Preferences::default());
        v.bind.demo(&log);
        v.window = Some((5.8, 6.));
        let id = signal_id(&log.channels[2]);
        let a = Grid::freeze(&v, &log, &id).unwrap();
        assert!(a.cells.iter().any(Option::is_none));
        assert!(a.cells.iter().flatten().all(|o| (5.8..=6.).contains(&o.time)));
        let mut b = Grid::freeze(&v, &log, &id).unwrap();
        assert_eq!(a.compatible(&b), Ok((1., 0.)));
        b.map.x.values[0] += 1.;
        assert!(a.compatible(&b).is_err());
    }
}
