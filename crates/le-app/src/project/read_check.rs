//! Warnings about a file that looks badly read, shown where it comes in and in
//! the Overview window. The file is looked at once, off the UI thread; a file
//! with nothing to say adds nothing to the screen.

use eframe::egui;
use le_core::preflight::bad_read;

use crate::app::background::Background;
use crate::chrome::icon;
use crate::kit;
use crate::theme::pal;

/// The warnings for one file. The bytes given to [`show`](Self::show) must be
/// the same file every time: make a new one for another file.
#[derive(Default)]
pub(crate) struct ReadCheck {
    job: Option<Background<Vec<String>>>,
    lines: Option<Vec<String>>,
}

impl ReadCheck {
    /// One line per sign of a faulty read, once the file has been looked at.
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, bytes: &[u8]) {
        if self.lines.is_none() {
            let job = self.job.get_or_insert_with(|| {
                let bytes = bytes.to_vec();
                Background::spawn(ui.ctx(), "lt-read-check", move || lines(&bytes))
            });
            if let Some(answer) = job.poll() {
                self.lines = Some(answer.unwrap_or_else(|failed| vec![failed.message("The check for a faulty read stopped.")]));
                self.job = None;
            }
        }
        for line in self.lines.iter().flatten() {
            kit::notice(ui, icon::WARNING, pal().warning(), line);
        }
    }

    /// Whether the file has been looked at (tests).
    #[cfg(test)]
    pub(crate) fn done(&self) -> bool {
        self.lines.is_some()
    }
}

fn lines(bytes: &[u8]) -> Vec<String> {
    bad_read::check(bytes).iter().map(ToString::to_string).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    /// Frames until `done`, giving the worker time between them.
    pub(crate) fn run_until<S>(h: &mut Harness<'_, S>, done: impl Fn(&S) -> bool) {
        let start = std::time::Instant::now();
        while !done(h.state()) {
            assert!(start.elapsed().as_secs() < 60, "the check did not answer");
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.run_steps(1);
        }
        h.run_steps(2);
    }

    fn harness(bytes: Vec<u8>) -> Harness<'static, ReadCheck> {
        let mut h = crate::test_harness()
            .with_size([500.0, 300.0])
            .with_context_setup(crate::theme::apply)
            .build_ui_state(move |ui, check: &mut ReadCheck| check.show(ui, &bytes), ReadCheck::default());
        run_until(&mut h, ReadCheck::done);
        h
    }

    #[test]
    fn a_line_for_each_sign_and_none_for_a_sound_file() {
        let h = harness(vec![0xFF; 4096]);
        assert!(h.query_by_label_contains("The whole file is the byte FF (4 KiB).").is_some());
        let sound: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8 ^ (i >> 8) as u8).collect();
        assert_eq!(bad_read::check(&sound), []);
        let h = harness(sound);
        assert!(h.query_by_label_contains("file").is_none());
    }
}
