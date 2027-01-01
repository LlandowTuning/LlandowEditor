//! Automatic pairing needs an exact, unambiguous identity. A manual pair
//! converts the entire secondary trace to the primary channel's units.
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Reference {
    Absolute,
    Gauge,
}

fn reference(c: &Channel) -> Option<Reference> {
    let unit = c.unit.trim().to_ascii_lowercase();
    if unit.ends_with("(g)") {
        return Some(Reference::Gauge);
    }
    if unit.ends_with("(a)") {
        return Some(Reference::Absolute);
    }
    let text = format!("{} {} {}", c.unit, c.id, c.name).to_ascii_lowercase();
    let tokens: Vec<_> = text.split(|ch: char| !ch.is_alphanumeric()).collect();
    if tokens.iter().any(|s| matches!(*s, "absolute" | "abs" | "psia" | "kpaa" | "bara")) {
        Some(Reference::Absolute)
    } else if tokens.iter().any(|s| matches!(*s, "gauge" | "relative" | "psig" | "kpag" | "barg")) {
        Some(Reference::Gauge)
    } else {
        None
    }
}

fn base(s: &str) -> String {
    let s = s.trim().to_ascii_lowercase();
    for suffix in [" absolute", " gauge", " relative", " abs", "(a)", "(g)", "(abs)", "(gauge)", "g", "a"] {
        if let Some(pressure) = s.strip_suffix(suffix)
            && conversion(pressure, "kPa").is_some()
        {
            return pressure.trim().into();
        }
    }
    s
}

#[derive(Clone, Copy)]
pub(crate) struct Comparison<'a> {
    pub(crate) channel: &'a Channel,
    pub(crate) mul: f64,
    pub(crate) add: f64,
    confirm: bool,
}
impl<'a> Comparison<'a> {
    fn new(a: &Channel, b: &'a Channel) -> Option<Self> {
        if a.states != b.states {
            return None;
        }
        let (au, bu) = (base(&a.unit), base(&b.unit));
        let (mul, add) = if a.id == b.id && au.is_empty() && au == bu { (1., 0.) } else { conversion(&bu, &au)? };
        let mut confirm = false;
        if conversion(&au, "kPa").is_some() {
            match (reference(a), reference(b)) {
                (Some(x), Some(y)) if x != y => return None,
                (Some(_), Some(_)) => (),
                _ => confirm = a.id != b.id || a.unit != b.unit || a.source != b.source,
            }
        }
        Some(Self { channel: b, mul, add, confirm })
    }
    pub(crate) fn at(self, t: f64, gaps: &[Gap]) -> Option<f64> {
        self.channel.at(t, gaps).map(|v| v * self.mul + self.add).filter(|v| v.is_finite())
    }
}

impl Charts {
    pub(super) fn selected(&self, id: usize, ch: &Channel, other: &Log) -> Option<usize> {
        if self.pending_pairs.contains_key(&id) {
            return None;
        }
        if let Some(&choice) = self.comparisons.get(&id) {
            return Comparison::new(ch, other.channels.get(choice)?).map(|_| choice);
        }
        let mut matching = other.channels.iter().enumerate().filter(|(_, c)| c.source == ch.source && c.id == ch.id && c.unit == ch.unit);
        let (index, c) = matching.next()?;
        if matching.next().is_some() {
            return None;
        }
        Comparison::new(ch, c).map(|_| index)
    }
    pub(crate) fn pair<'a>(&self, id: usize, ch: &Channel, other: &'a Log) -> Option<Comparison<'a>> {
        Comparison::new(ch, other.channels.get(self.selected(id, ch, other)?)?)
    }
    pub(super) fn choose_comparison(
        &mut self,
        ui: &mut Ui,
        id: usize,
        ch: &Channel,
        other: &Log,
        (t, reading): (f64, Option<f64>),
        unit: &str,
    ) {
        let selected = self.selected(id, ch, other);
        let mut choice = self.pending_pairs.get(&id).copied().or(selected);
        let label = |i: usize| format!("B #{} · {}", i + 1, identity(&other.channels[i]));
        let title = ui.label("Compare");
        let prev = choice;
        egui::ComboBox::from_id_salt(("choose-b", id))
            .selected_text(choice.map_or_else(|| "Choose a B source…".into(), label))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut choice, None, "Automatic · exact matches only");
                for (i, c) in other.channels.iter().enumerate() {
                    if let Some(pair) = Comparison::new(ch, c) {
                        let mut name = label(i);
                        if pair.confirm {
                            name.push_str(" · check pressure reference");
                        }
                        ui.selectable_value(&mut choice, Some(i), name);
                    }
                }
            })
            .response
            .labelled_by(title.id);
        if choice != prev {
            self.pending_pairs.remove(&id);
            self.comparisons.remove(&id);
            self.cache.remove(&(true, id));
            if let Some(i) = choice {
                if Comparison::new(ch, &other.channels[i]).is_some_and(|p| p.confirm) {
                    self.pending_pairs.insert(id, i);
                } else {
                    self.comparisons.insert(id, i);
                }
            }
        }
        if let Some(&i) = self.pending_pairs.get(&id) {
            ui.colored_label(warning(), "Check absolute or gauge pressure on both loggers.");
            if ui.small_button("Confirm same reference").clicked() {
                self.comparisons.insert(id, i);
                self.pending_pairs.remove(&id);
                self.cache.remove(&(true, id));
            } else {
                return;
            }
        }
        if let Some(pair) = self.pair(id, ch, other) {
            let (scale, offset) = conversion(&ch.unit, unit).unwrap_or((1., 0.));
            let b = pair.at(t, &other.gaps);
            ui.monospace(b.map_or("—".into(), |v| format!("B {} {unit}", num(v * scale + offset))));
            if let Some((a, b)) = reading.zip(b) {
                ui.monospace(format!("A − B {} {}", num((a - b) * scale), difference_unit(unit)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_pair_converts_pressure_and_blocks_opposite_references() {
        let a = Channel { source: "ECU".into(), id: "manifold_absolute".into(), unit: "kPa".into(), ..Default::default() };
        let mut b = Log {
            channels: vec![Channel {
                source: "Bench".into(),
                id: "boost".into(),
                unit: "bar abs".into(),
                samples: vec![numeric(0., 1.2)],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut chart = Charts::default();
        assert!(chart.pair(0, &a, &b).is_none());
        chart.comparisons.insert(0, 0);
        let p = chart.pair(0, &a, &b).unwrap();
        assert_eq!(p.at(0., &[]), Some(120.));
        assert!(!p.confirm);
        b.channels[0].unit = "bar".into();
        assert!(chart.pair(0, &a, &b).unwrap().confirm);
        b.channels[0].unit = "bar(g)".into();

        assert!(chart.pair(0, &a, &b).is_none());
        b.channels[0].unit = "rpm".into();
        assert!(chart.pair(0, &a, &b).is_none());
    }
}
