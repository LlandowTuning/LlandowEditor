//! User-initiated LAN discovery, live source management and capture controls.
use std::sync::{Arc, mpsc};

use eframe::egui;
use le_telemetry::{Channel, Quality};
use time::OffsetDateTime;

use crate::App;

impl App {
    pub(crate) fn network_ui(&mut self, ctx: &egui::Context) {
        self.poll_discovery();
        if !self.network {
            return;
        }
        let mut open = true;
        egui::Window::new("Live sources · LTN")
            .open(&mut open)
            .collapsible(false)
            .default_pos(egui::pos2((ctx.content_rect().width() * 0.5 - 325.).max(20.), 80.))
            .default_width(650.)
            .default_height(220.)
            .min_width(440.)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.label("Use a trusted local network. LTN traffic is unauthenticated and unencrypted.");
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    let label = ui.add_sized([88., 22.], egui::Label::new("Source"));
                    let address = ui
                        .add(
                            egui::TextEdit::singleline(&mut self.live.endpoint)
                                .desired_width((ui.available_width() - 105.).max(120.))
                                .hint_text("host:50423 or ws://host:50422/ltnexus/live"),
                        )
                        .labelled_by(label.id);
                    if ui.button("Connect").clicked() || (address.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                        self.connect(self.live.endpoint.clone(), None);
                    }
                });
                ui.horizontal(|ui| {
                    let label = ui.add_sized([88., 22.], egui::Label::new("Discovery"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.live.target)
                            .desired_width((ui.available_width() - 105.).max(120.))
                            .hint_text("IPv4 host or broadcast address"),
                    )
                    .labelled_by(label.id);
                    if self.live.probe.is_some() {
                        ui.spinner();
                        ui.label("Looking…");
                    } else if ui.button("Discover").on_hover_text("Send one UDP discovery request to the address shown.").clicked() {
                        self.discover_sources();
                    }
                });
                ui.weak("TCP uses port 50423. For WebSocket use ws://host:50422/ltnexus/live.");
                if !self.live.found.is_empty() {
                    self.discovered_sources(ui);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.strong(format!("Selected sources ({})", self.live.sources.len()));
                    self.record_button(ui);
                });
                if self.live.sources.is_empty() {
                    ui.weak("Enable LTN streaming in LT Nexus Datalog, then connect to the logger.");
                } else {
                    ui.weak("Choose channels here or in the sidebar. Recording keeps the initial selection.");
                    self.trigger_ui(ui);
                    self.live_extrema(ui);
                    self.source_list(ui);
                }
                ui.separator();
                ui.label(&self.status);
            });
        self.network = open;
    }

    fn poll_discovery(&mut self) {
        let Some(probe) = &self.live.probe else {
            return;
        };
        self.status = match probe.try_recv() {
            Ok(Ok(entries)) => {
                self.live.found = entries;
                if self.live.found.is_empty() {
                    "No replies. Try the logger’s address directly.".into()
                } else if self.live.found.len() == 1 {
                    "Found one LTN source".into()
                } else {
                    format!("Found {} LTN sources", self.live.found.len())
                }
            }
            Ok(Err(err)) => format!("Discovery failed · {err}"),
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => "Discovery stopped unexpectedly".into(),
        };
        self.live.probe = None;
    }

    fn discover_sources(&mut self) {
        self.live.found.clear();
        let target = self.live.target.clone();
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new().name("LTN discovery".into()).spawn(move || {
            let _ = tx.send(le_ltn::discover(target));
        }) {
            Ok(_) => self.live.probe = Some(rx),
            Err(err) => self.status = format!("Could not start discovery · {err}"),
        }
    }

    fn discovered_sources(&mut self, ui: &mut egui::Ui) {
        let mut connect = None;
        egui::ScrollArea::vertical().id_salt("found").max_height(120.).show(ui, |ui| {
            for entry in &self.live.found {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(&entry.name).on_hover_text(&entry.source_id);
                    let already = self.live.sources.iter().any(|s| s.id == entry.source_id);
                    if already {
                        ui.weak("Selected");
                    }
                    for addr in [&entry.tcp, &entry.ws].into_iter().flatten() {
                        if ui.add_enabled(!already, egui::Button::new(addr)).on_hover_text("Connect to this source").clicked() {
                            connect = Some((addr.clone(), entry.source_id.clone()));
                        }
                    }
                });
            }
        });
        if let Some((addr, id)) = connect {
            self.connect(addr, Some(id));
        }
    }

    fn source_list(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        let last_recording = self.live.rec.is_some() && self.live.sources.len() == 1;
        let now = self.live.now();
        egui::ScrollArea::vertical().id_salt("connected").max_height(320.).show(ui, |ui| {
            for (i, source) in self.live.sources.iter().enumerate() {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if !source.name.is_empty() {
                        ui.strong(&source.name).on_hover_text(&source.id);
                    }
                    ui.monospace(&source.endpoint);
                    if ui
                        .add_enabled(!last_recording, egui::Button::new("Disconnect"))
                        .on_disabled_hover_text("Stop recording before disconnecting the last source.")
                        .clicked()
                    {
                        remove = Some(i);
                    }
                });
                ui.label(&source.status);
                if source.run.is_empty() {
                    continue;
                }
                egui::CollapsingHeader::new("Channels").id_salt(i).default_open(i == 0).show(ui, |ui| {
                    let row = ui.spacing().interact_size.y;
                    egui::ScrollArea::vertical().id_salt(("channels", i)).max_height(180.).show_rows(
                        ui,
                        row,
                        source.catalogue.len(),
                        |ui, range| {
                            for input in &source.catalogue[range] {
                                let Some(&index) = source.slots.get(&input.id) else {
                                    continue;
                                };
                                let channel = &self.log.channels[index];
                                ui.horizontal(|ui| {
                                    let mut checked = self.visible.contains(&index);
                                    let checkbox = ui.checkbox(&mut checked, "").on_hover_text("Show on timeline");
                                    let name_width = (ui.available_width() * 0.48).max(100.);
                                    let label = ui
                                        .add_sized([name_width, row], egui::Label::new(&input.name).truncate())
                                        .on_hover_text(format!("{}  ·  {}", input.group, input.id));
                                    if checkbox.labelled_by(label.id).changed() {
                                        if checked {
                                            self.visible.push(index)
                                        } else {
                                            self.visible.retain(|&n| n != index);
                                        }
                                    }
                                    let priority = input.priority.map_or_else(|| "—".to_owned(), |p| format!("P{p}"));
                                    ui.add_sized([50., row], egui::Label::new(priority)).on_hover_text("Publisher display priority");
                                    let value = readout(channel, now);
                                    let unit = if input.unit.is_empty() { String::new() } else { format!(" {}", input.unit) };
                                    ui.add(egui::Label::new(egui::RichText::new(format!("{value}{unit}")).monospace()).truncate())
                                        .on_hover_text(value);
                                });
                            }
                        },
                    );
                });
            }
        });
        if let Some(i) = remove {
            let log = Arc::make_mut(&mut self.log);
            self.live.disconnect(i, log);
            if self.derived.update(log, self.live.now(), &mut Default::default()) {
                self.chart.reset_traces();
            }
            if self.live.sources.is_empty() {
                self.following = false;
            }
            self.status = self.live.notice.take().unwrap_or_else(|| "Source disconnected".into());
        }
    }

    fn trigger_ui(&mut self, ui: &mut egui::Ui) {
        if self.live.rec.is_some() {
            return;
        }
        if self.live.armed() {
            ui.weak("Armed · waiting for a low sample, then a rising edge");
            return;
        }
        ui.collapsing("Trigger recording", |ui| {
            ui.label("Start on a rise to the threshold. Save and disarm on the first reading below it.");
            let label = |i: usize| {
                let ch = &self.log.channels[i];
                format!("{} ({}) · {} / {}", ch.name, ch.unit, ch.source, ch.id)
            };
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_label("Trigger channel")
                    .selected_text(self.live.trigger_channel.map_or_else(|| "Choose a channel".into(), label))
                    .width(230.)
                    .truncate()
                    .show_ui(ui, |ui| {
                        for src in &self.live.sources {
                            if src.run.is_empty() {
                                continue;
                            }
                            for ch in &src.catalogue {
                                if ch.numeric
                                    && let Some(&slot) = src.slots.get(&ch.id)
                                {
                                    ui.selectable_value(&mut self.live.trigger_channel, Some(slot), label(slot));
                                }
                            }
                        }
                    });
                let threshold = ui.label("Threshold");
                ui.add(egui::DragValue::new(&mut self.live.threshold).speed(0.1)).labelled_by(threshold.id);
                if ui.add_enabled(self.live.trigger_channel.is_some(), egui::Button::new("Arm to file…")).clicked()
                    && let Some(slot) = self.live.trigger_channel
                    && let Some(path) = Self::capture_path()
                {
                    self.status = match self.live.arm(path.clone(), &self.log, slot, self.live.threshold) {
                        Ok(()) => format!("Armed · {} ≥ {} · {}", label(slot), self.live.threshold, path.display()),
                        Err(e) => e,
                    };
                }
            });
        });
    }

    fn live_extrema(&mut self, ui: &mut egui::Ui) {
        ui.collapsing("Live minimum and maximum", |ui| {
            if ui.button("Reset all channels").clicked() {
                self.live.reset_extrema(None);
            }
            ui.weak("Fresh numeric readings since reset. Recording and trace history are unchanged.");
            let now = self.live.now();
            egui::ScrollArea::both().id_salt("extrema").max_height(180.).show(ui, |ui| {
                egui::Grid::new("live ranges").striped(true).show(ui, |ui| {
                    for label in ["Source / Channel", "Unit", "Minimum", "Current", "Maximum", "Since (s)", ""] {
                        ui.strong(label);
                    }
                    ui.end_row();
                    for (i, ch) in self.log.channels.iter().enumerate() {
                        let Some(range) = self.live.extrema.get(&i).copied() else { continue };
                        ui.label(format!("{} / {}", self.live.labels.get(&ch.source).unwrap_or(&ch.source), ch.name))
                            .on_hover_text(format!("{} / {}", ch.source, ch.id));
                        ui.label(&ch.unit);
                        ui.monospace(crate::ui::num(range.low));
                        ui.monospace(range.current(ch, now).map_or_else(|| "—".into(), crate::ui::num));
                        ui.monospace(crate::ui::num(range.high));
                        ui.monospace(format!("{:.2}", self.live.since(i)));
                        if ui.small_button("Reset").on_hover_text(format!("Reset {}", ch.name)).clicked() {
                            self.live.reset_extrema(Some(i));
                        }
                        ui.end_row();
                    }
                });
            });
        });
    }

    pub(crate) fn record_button(&mut self, ui: &mut egui::Ui) {
        if self.live.armed() {
            if ui.button("Disarm trigger").clicked() {
                self.status = self.live.finish().err().unwrap_or_else(|| "Trigger disarmed".into());
            }
            return;
        }
        if self.live.rec.is_some() {
            if ui.button(egui::RichText::new("Stop recording").strong().color(crate::ui::warning())).clicked() {
                self.status = match self.live.finish() {
                    Ok(()) => "Recording saved".into(),
                    Err(e) => e,
                };
            }
            return;
        }
        let ready = self.live.sources.iter().any(|s| !s.run.is_empty() && s.selected.iter().any(|id| id != "user.mark"));
        if !ui
            .add_enabled(ready, egui::Button::new("Record…"))
            .on_disabled_hover_text("Connect an LTN source and select channels first.")
            .on_hover_text("Save the current subscription to a new .ltcapture file.")
            .clicked()
        {
            return;
        }
        self.record_dialog();
    }

    fn capture_path() -> Option<std::path::PathBuf> {
        let now = OffsetDateTime::now_utc();
        let name = format!(
            "LTN-{:04}{:02}{:02}-{:02}{:02}{:02}Z.ltcapture",
            now.year(),
            now.month() as u8,
            now.day(),
            now.hour(),
            now.minute(),
            now.second()
        );
        let mut path = rfd::FileDialog::new()
            .set_title("Record to a new file")
            .set_file_name(name)
            .add_filter("LTN capture", &["ltcapture"])
            .save_file()?;
        if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("ltcapture")) {
            path = path.with_added_extension("ltcapture");
        }
        Some(path)
    }
    pub fn record_dialog(&mut self) {
        let Some(path) = Self::capture_path() else { return };
        self.status = if path.exists() {
            "Choose a new filename. Existing recordings are kept intact.".into()
        } else {
            match self.live.start_recording(&path, &self.log) {
                Ok(()) => format!("Recording to {}", path.display()),
                Err(err) => err,
            }
        };
    }
}

fn readout(channel: &Channel, t: f64) -> String {
    let Some(sample) = channel.sample_at(t, &[]) else {
        return if channel.samples.is_empty() { "—" } else { "Stale" }.into();
    };
    match sample.quality {
        Quality::Error => "Error".into(),
        Quality::Unavailable => "Unavailable".into(),
        Quality::Good => sample.number().map(crate::ui::num).or_else(|| sample.text.clone()).unwrap_or_else(|| "—".into()),
    }
}
