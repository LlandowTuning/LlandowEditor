//! Window timing, including benchmark sampling and the watchdog heartbeat.

use crate::*;

pub(crate) struct Timing {
    pub(crate) process_start: Instant,
    /// Only the current image load. Startup and time spent browsing are separate.
    pub(crate) load_ms: Option<f64>,
    pub(crate) first_ui_ms: Option<f64>,
    pub(crate) interactive_ms: Option<f64>,
    /// When eframe handed over (window and GPU ready), and how long our first frame took.
    pub(crate) app_created_ms: f64,
    pub(crate) first_frame_ms: Option<f64>,
    /// When the launch-check cover went up, while it is up.
    pub(crate) covered_since: Option<Instant>,
    /// Time the cover was up before the editor first showed: the launch check,
    /// and on a first run the sign-in and registration. Excluded from the startup benchmark.
    pub(crate) check_ms: f64,
    pub(crate) vsync: bool,
    pub(crate) bench: Option<Bench>,
    pub(crate) recent_ui_ms: VecDeque<f64>,
    /// Milliseconds since process start of the last painted frame; read by the bench watchdog.
    pub(crate) heartbeat: Arc<AtomicU64>,
}

impl Timing {
    pub(crate) fn new(process_start: Instant, vsync: bool) -> Self {
        Self {
            process_start,
            vsync,
            load_ms: None,
            first_ui_ms: None,
            interactive_ms: None,
            app_created_ms: 0.0,
            first_frame_ms: None,
            covered_since: None,
            check_ms: 0.0,
            bench: None,
            recent_ui_ms: VecDeque::new(),
            heartbeat: Arc::new(AtomicU64::new(0)),
        }
    }

    pub(crate) fn begin(&mut self) -> Instant {
        let frame_start = Instant::now();
        self.heartbeat.store(self.process_start.elapsed().as_millis() as u64, Ordering::Relaxed);
        // The second call means the first frame has been presented: the app is interactive.
        if self.first_ui_ms.is_some() && self.interactive_ms.is_none() {
            self.interactive_ms = Some(self.process_start.elapsed().as_secs_f64() * 1e3 - self.check_ms);
        }

        frame_start
    }

    fn status(&self) -> String {
        let mut timings = Vec::new();
        if let Some(ms) = self.load_ms {
            timings.push(format!("load {ms:.0} ms"));
        }
        if !self.recent_ui_ms.is_empty() {
            let mean = self.recent_ui_ms.iter().sum::<f64>() / self.recent_ui_ms.len() as f64;
            let max = self.recent_ui_ms.iter().cloned().fold(0.0, f64::max);
            timings.push(format!("ui {mean:.2} ms avg / {max:.2} ms max"));
        }
        timings.join("  ·  ")
    }

    pub(crate) fn show(&self, ui: &mut egui::Ui) {
        // Draw timings only when they fit beside the rest of the status bar.
        let text = self.status();
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let width = ui.painter().layout_no_wrap(text.clone(), font, egui::Color32::WHITE).size().x;
        if !text.is_empty() && ui.available_width() > width + 16.0 {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.monospace(text);
            });
        }
    }
}

impl EditorWindow {
    pub(crate) fn finish_frame(&mut self, ctx: &egui::Context, frame_start: Instant, cpu_usage: Option<f32>) {
        let ui_time = frame_start.elapsed();
        if self.timing.first_ui_ms.is_none() {
            self.timing.first_ui_ms = Some(self.timing.process_start.elapsed().as_secs_f64() * 1e3);
            self.timing.first_frame_ms = Some(ui_time.as_secs_f64() * 1e3);
            ctx.request_repaint();
        }
        // A frame of over a second was waiting on a system dialog (a file picker runs
        // inside the frame), not drawing: it would only hide the real figures.
        if ui_time.as_secs_f64() < 1.0 {
            self.timing.recent_ui_ms.push_back(ui_time.as_secs_f64() * 1e3);
        }
        if self.timing.recent_ui_ms.len() > 120 {
            self.timing.recent_ui_ms.pop_front();
        }

        if let Some(b) = &mut self.timing.bench {
            b.record(frame_start, ui_time, cpu_usage);
            if b.done {
                let open = OpenTimings {
                    source: self.source.clone(),
                    bytes: self.grid.image.len(),
                    load_ms: self.timing.load_ms.unwrap_or_default(),
                    first_ui_ms: self.timing.first_ui_ms.unwrap_or(0.0),
                    interactive_ms: self.timing.interactive_ms.unwrap_or(0.0),
                    app_created_ms: self.timing.app_created_ms,
                    first_frame_ms: self.timing.first_frame_ms.unwrap_or(0.0),
                    vsync: self.timing.vsync,
                };
                if let Err(e) = b.write_report(&open, &self.grid, &self.plot) {
                    eprintln!("could not write bench report: {e}");
                }
                self.timing.bench = None;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            } else {
                ctx.request_repaint();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_reports_only_the_current_load() {
        let mut timing = Timing::new(Instant::now(), true);
        timing.interactive_ms = Some(97_469.0);
        timing.check_ms = 20_000.0;
        assert!(timing.status().is_empty());
        timing.load_ms = Some(12.0);
        assert_eq!(timing.status(), "load 12 ms");
    }
}
