//! Outgoing CSV only. Use the union of selected observation times, never
//! invent a sample at a mark, hold a previous value or interpolate through loss.
use super::*;
use std::io::Write;

pub struct Options {
    start: f64,
    end: f64,
    absolute: bool,
}

impl Options {
    pub fn visible((start, end): (f64, f64)) -> Self {
        Self { start, end, absolute: false }
    }

    fn write(&self, writer: impl Write, log: &Log, visible: &[usize]) -> Result<usize, csv::Error> {
        let invalid = |why| std::io::Error::new(std::io::ErrorKind::InvalidInput, why);
        if visible.is_empty() || !self.start.is_finite() || !self.end.is_finite() || self.start > self.end {
            return Err(invalid("Choose visible channels and an ordered time interval.").into());
        }
        let origin = if self.absolute {
            log.start_utc.filter(|t| t.is_finite()).ok_or_else(|| invalid("Recording has no UTC origin."))?
        } else {
            0.
        };
        let mut times = Vec::new();
        let mut columns = vec![];
        let mut header = vec![if self.absolute { "unix_utc_s".to_owned() } else { "elapsed_s".to_owned() }];
        for &slot in visible {
            let ch = log.channels.get(slot).ok_or_else(|| invalid("Channel no longer present."))?;
            header.push(format!("#{} · {} / {} · {} [{}]", slot + 1, ch.source, ch.id, ch.name, ch.unit));
            let a = ch.samples.partition_point(|s| s.t < self.start);
            let b = ch.samples.partition_point(|s| s.t <= self.end);
            let records = &ch.samples[a..b];
            times.extend(records.iter().map(|s| s.t));
            columns.push(records);
        }
        times.sort_unstable_by(f64::total_cmp);
        times.dedup();
        if times.is_empty() {
            return Err(invalid("No selected observations in this interval.").into());
        }
        let mut csv = csv::Writer::from_writer(writer);
        csv.write_record(header)?;
        for &t in &times {
            csv.write_field((origin + t).to_string())?;
            let lost = intersects(&log.gaps, t, t);
            for records in &mut columns {
                let mut current = None;
                while let Some((s, rest)) = records.split_first().filter(|(s, _)| s.t == t) {
                    current = Some(s);
                    *records = rest;
                }
                if !lost && let Some(s) = current.filter(|s| s.quality == Quality::Good) {
                    if let Some(v) = s.number() {
                        csv.write_field(v.to_string())?;
                    } else {
                        csv.write_field(s.text.as_deref().unwrap_or_default())?;
                    }
                } else {
                    csv.write_field("")?;
                }
            }
            csv.write_record(std::iter::empty::<&str>())?;
        }
        csv.flush()?;
        Ok(times.len())
    }
}

pub(crate) fn interval(ui: &mut egui::Ui, log: &Log, start: &mut f64, end: &mut f64) {
    for (title, value) in [("From", start), ("To", end)] {
        ui.horizontal(|ui| {
            let label = ui.label(title);
            ui.add(egui::DragValue::new(value).speed(0.01).suffix(" s")).labelled_by(label.id);
            if !log.marks.is_empty() {
                egui::ComboBox::from_id_salt(("time mark", title))
                    .selected_text("Select mark…")
                    .show_ui(ui, |ui| {
                        for m in &log.marks {
                            ui.selectable_value(value, m.t, format!("{:.3} s · {}", m.t, m.label));
                        }
                    })
                    .response
                    .labelled_by(label.id);
            }
        });
    }
}

impl App {
    pub fn export_dialog(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let Some(mut opts) = self.csv_options.take() else { return };
        let mut close = false;
        egui::Window::new("Export CSV").open(&mut open).collapsible(false).default_width(420.).show(ctx, |ui| {
            if ui.button("All timestamped samples…").clicked() {
                self.export();
                close = true;
            }
            ui.weak("One row per sample, preserving channel identity, quality and raw fields.");
            ui.separator();
            ui.strong(format!("Wide table · {} selected channels", self.visible.len()));
            ui.weak(
                "Original sample times only. Other cells, gaps and invalid readings stay blank. Last observation wins at identical times.",
            );
            interval(ui, &self.log, &mut opts.start, &mut opts.end);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Visible interval").clicked() {
                    (opts.start, opts.end) = self.range();
                }
                if ui.button("Whole recording").clicked() {
                    (opts.start, opts.end) = (0., self.end());
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(&mut opts.absolute, false, "Elapsed seconds");
                ui.add_enabled_ui(self.log.start_utc.is_some_and(f64::is_finite), |ui| {
                    ui.radio_value(&mut opts.absolute, true, "UTC Unix seconds");
                });
            });
            if ui.add_enabled(opts.start <= opts.end && !self.visible.is_empty(), egui::Button::new("Export selected interval…")).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_title("Export selected observations")
                    .add_filter("CSV", &["csv"])
                    .set_file_name("channels.csv")
                    .save_file()
            {
                // Validate before opening a destination to avoid truncating a
                // previous export on an empty or invalid selection.
                self.status = if !self.visible.iter().any(|&i| {
                    let s = &self.log.channels[i].samples;
                    s.get(s.partition_point(|s| s.t < opts.start)).is_some_and(|s| s.t <= opts.end)
                }) {
                    "No selected observations in this interval.".into()
                } else {
                    match std::fs::File::create(&path).map_err(csv::Error::from).and_then(|file| opts.write(file, &self.log, &self.visible))
                    {
                        Ok(n) => {
                            close = true;
                            format!("Exported {n} aligned times to {}", path.display())
                        }
                        Err(e) => format!("Could not export · {e}"),
                    }
                };
            }
        });
        if open && !close {
            self.csv_options = Some(opts);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_interval_excludes_hidden_times_and_blanks_gaps_and_unpaired_samples() {
        let ch = |id: &str, samples| Channel { source: "ECU".into(), id: id.into(), unit: "V".into(), samples, ..Default::default() };
        let mut log = Log {
            start_utc: Some(1000.),
            channels: vec![
                ch("fast", vec![numeric(0., 1.), numeric(1., 2.), numeric(1.5, 3.), numeric(2., 4.), numeric(3., 5.)]),
                ch("hidden", vec![numeric(1.4, 42.)]),
                ch(
                    "slow",
                    vec![
                        numeric(1., 7.),
                        numeric(1., 8.),
                        numeric(1.75, 9.),
                        Sample { t: 2., quality: Quality::Error, ..Default::default() },
                    ],
                ),
            ],
            gaps: vec![Gap { start: 1.7, end: 1.8, ..Default::default() }],
            ..Default::default()
        };
        let mut options = Options::visible((1., 2.));
        for absolute in [false, true] {
            options.absolute = absolute;
            let mut buffer = vec![];
            assert_eq!(options.write(&mut buffer, &log, &[2, 0]).unwrap(), 4);
            let text = String::from_utf8(buffer).unwrap();
            assert!(!text.contains("hidden"));
            let body = text.lines().skip(1).collect::<Vec<_>>();
            if absolute {
                assert_eq!(body, ["1001,8,2", "1001.5,,3", "1001.75,,", "1002,,4"]);
            } else {
                assert_eq!(body, ["1,8,2", "1.5,,3", "1.75,,", "2,,4"]);
            }
        }
        log.start_utc = None;
        assert!(options.write(vec![], &log, &[0]).is_err());
    }
}
