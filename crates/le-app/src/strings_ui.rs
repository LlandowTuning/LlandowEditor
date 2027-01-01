//! The Text strings window: every run of readable ASCII text in the memory on
//! screen, with its address and length. A click goes to a run and selects its
//! bytes. The scan ([`le_core::strings`]) runs off the UI thread on a copy of
//! the bytes, and again whenever they or the shortest length change.

use std::ops::Range;

use eframe::egui::{self, RichText};
use le_core::strings::{self, MAX_TEXT_RUN, MIN_TEXT_RUN, TextRuns};
use le_ui::dialog;

use crate::app::background::Background;
use crate::app::document::ImageSession;
use crate::grid::HexGrid;

/// At most this many strings are listed.
const LIMIT: usize = 100_000;
/// A row shows this much of a long string; Copy takes all of it.
const SHOWN: usize = 200;

/// What a list was made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key {
    session: ImageSession,
    revision: u64,
    min_len: usize,
}

struct Listing {
    key: Key,
    bytes: Vec<u8>,
    found: TextRuns,
}

impl Listing {
    fn new(key: Key, bytes: Vec<u8>, limit: usize) -> Self {
        let found = strings::text_runs(&bytes, key.min_len, limit);
        Self { key, bytes, found }
    }

    /// A run holds plain ASCII only, so every byte is one character.
    fn text(&self, run: &Range<usize>) -> String {
        self.bytes[run.clone()].iter().map(|&b| char::from(b)).collect()
    }

    /// The runs that hold `filter`, whatever its case.
    fn matching(&self, filter: &str) -> Vec<usize> {
        let needle = filter.as_bytes();
        let holds =
            |r: &Range<usize>| needle.is_empty() || self.bytes[r.clone()].windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle));
        self.found.runs.iter().enumerate().filter(|(_, r)| holds(r)).map(|(i, _)| i).collect()
    }
}

pub struct TextStrings {
    pub open: bool,
    /// The shortest run listed, kept in the settings.
    pub min_len: usize,
    filter: String,
    job: Option<(Key, Background<Listing>)>,
    /// The last scan, or why it failed. A failed scan is not repeated for the same bytes.
    listing: Option<Result<Listing, (Key, String)>>,
    /// The filter last applied and the runs it left.
    matching: Option<(String, Vec<usize>)>,
    /// The run last clicked, which Copy takes.
    picked: Option<Range<usize>>,
}

impl TextStrings {
    pub fn new(min_len: usize) -> Self {
        Self {
            open: false,
            min_len: min_len.clamp(MIN_TEXT_RUN, MAX_TEXT_RUN),
            filter: String::new(),
            job: None,
            listing: None,
            matching: None,
            picked: None,
        }
    }

    fn key(&self, grid: &HexGrid) -> Key {
        Key { session: grid.session, revision: grid.image.revision(), min_len: self.min_len }
    }

    /// Take a finished scan, and start one if the list no longer matches the bytes.
    fn update(&mut self, ctx: &egui::Context, grid: &HexGrid) {
        if let Some((key, answer)) = self.job.as_ref().and_then(|(key, job)| Some((*key, job.poll()?))) {
            self.job = None;
            self.listing = Some(answer.map_err(|failed| (key, failed.message("The text could not be read."))));
            self.matching = None;
            if let (Some(picked), Some(Ok(l))) = (&self.picked, &self.listing)
                && !l.found.runs.contains(picked)
            {
                self.picked = None;
            }
        }
        let key = self.key(grid);
        let had = match &self.listing {
            Some(Ok(l)) => Some(l.key),
            Some(Err((key, _))) => Some(*key),
            None => None,
        };
        if had.is_some_and(|k| k.session != key.session) {
            // Another image: its strings and the one picked mean nothing here.
            (self.listing, self.matching, self.picked) = (None, None, None);
        }
        if had != Some(key) && self.job.is_none() {
            let bytes = grid.image.data().to_vec();
            self.job = Some((key, Background::spawn(ctx, "lt-text-strings", move || Listing::new(key, bytes, LIMIT))));
        }
    }

    /// Draw the window. True when the shortest length changed, for the settings.
    pub fn show(&mut self, ctx: &egui::Context, grid: &mut HexGrid) -> bool {
        if !self.open {
            // Do not keep a copy of the image behind a closed window.
            if self.listing.is_some() || self.job.is_some() {
                *self = Self { filter: std::mem::take(&mut self.filter), ..Self::new(self.min_len) };
            }
            return false;
        }
        self.update(ctx, grid);
        let before = self.min_len;
        let mut open = true;
        let mut clicked = None;
        // Up and left of where the Differences list sits, and free to be moved:
        // the two are often open together.
        let content = ctx.content_rect();
        let place = (content.right_bottom() - egui::vec2(560. + 70., 440. + 130.)).max(content.left_top());
        dialog::window(ctx, "Text strings")
            .open(&mut open)
            .default_size([560., 440.])
            .default_pos(place)
            .show(ctx, |ui| self.contents(ui, grid, &mut clicked));
        if let Some(run) = clicked {
            // The whole cells that hold the text, as the hex view selects them.
            let start = grid.align(run.start);
            let end = grid.align(run.end - 1) + grid.view.mode.width();
            grid.select_ranges(std::iter::once(start..end.min(grid.image.len())).collect());
            self.picked = Some(run);
        }
        self.open = open;
        self.min_len != before
    }

    fn contents(&mut self, ui: &mut egui::Ui, grid: &HexGrid, clicked: &mut Option<Range<usize>>) {
        ui.horizontal_wrapped(|ui| {
            let l = ui.label("At least");
            ui.add(crate::spin::Spin::new(&mut self.min_len).range(MIN_TEXT_RUN..=MAX_TEXT_RUN)).labelled_by(l.id);
            ui.label("characters");
            ui.add_space(8.);
            let l = ui.label("Filter");
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("text to look for").desired_width(170.)).labelled_by(l.id);
            let picked = self.picked.as_ref().zip(self.listing.as_ref().and_then(|l| l.as_ref().ok()));
            if ui
                .add_enabled(picked.is_some(), egui::Button::new("Copy"))
                .on_hover_text("Copy the text of the chosen string")
                .on_disabled_hover_text("Click a string first")
                .clicked()
                && let Some((run, listing)) = picked
            {
                ui.ctx().copy_text(listing.text(run));
            }
        });
        let listing = match &self.listing {
            None => {
                ui.weak("Looking for text…");
                return;
            }
            Some(Err((_, e))) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
                return;
            }
            Some(Ok(listing)) => listing,
        };
        if self.matching.as_ref().is_none_or(|(filter, _)| *filter != self.filter) {
            self.matching = Some((self.filter.clone(), listing.matching(&self.filter)));
        }
        let shown = &self.matching.as_ref().unwrap().1;
        let total = listing.found.runs.len();
        let plural = if total == 1 { "" } else { "s" };
        dialog::heading(
            ui,
            &if self.filter.is_empty() { format!("{total} string{plural}") } else { format!("{} of {total} string{plural}", shown.len()) },
        );
        if listing.found.truncated {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("Stopped at {total} strings. Raise the shortest length to reach the rest of the file."),
            );
        }
        ui.separator();
        let row_h = (ui.text_style_height(&egui::TextStyle::Monospace) + 4.).max(ui.spacing().interact_size.y);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, shown.len(), |ui, rows| {
            for &i in &shown[rows] {
                let run = &listing.found.runs[i];
                let part = listing.text(&(run.start..run.end.min(run.start + SHOWN)));
                let more = if run.len() > SHOWN { "…" } else { "" };
                let line = RichText::new(format!("{:08X}  {:>5}  {part}{more}", run.start, run.len())).monospace();
                let row = ui.add(
                    egui::Button::selectable(self.picked.as_ref() == Some(run), line)
                        .truncate()
                        .min_size(egui::vec2(ui.available_width(), row_h)),
                );
                row.context_menu(|ui| {
                    if ui.button("Copy text").clicked() {
                        ui.ctx().copy_text(listing.text(run));
                        ui.close();
                    }
                });
                // The length of an image never changes, so an older list still points inside it.
                if row.clicked() && run.end <= grid.image.len() {
                    *clicked = Some(run.clone());
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use le_core::{DataMode, Image};

    type State = (TextStrings, HexGrid);

    fn harness(bytes: Vec<u8>) -> Harness<'static, State> {
        let mut window = TextStrings::new(5);
        window.open = true;
        crate::test_harness().with_size([1000., 800.]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (window, grid): &mut State| {
                window.show(ui.ctx(), grid);
                grid.show(ui);
            },
            (window, HexGrid::new(Image::new(bytes))),
        )
    }

    /// Run frames until the list matches the bytes on screen.
    fn settle(h: &mut Harness<'static, State>) {
        for _ in 0..1000 {
            // The scan's answer may ask for more frames than one `run` allows: that is not a failure here.
            let _ = h.run_ok();
            let (window, grid) = h.state();
            if matches!(&window.listing, Some(Ok(l)) if l.key == window.key(grid)) {
                crate::tests::settled(h);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the scan did not finish");
    }

    fn sample() -> Vec<u8> {
        let mut bytes = vec![0xFF; 512];
        bytes[0x21..0x2B].copy_from_slice(b"1037394751");
        bytes[0x80..0x84].copy_from_slice(b"EDC1");
        bytes[0x100..0x106].copy_from_slice(b"Boost!");
        bytes
    }

    #[test]
    fn a_click_selects_the_bytes_and_copy_takes_the_text() {
        let mut h = harness(sample());
        settle(&mut h);
        h.get_by_label("2 strings");
        assert!(h.query_by_label_contains("EDC1").is_none(), "four characters are too few");
        h.get_by_label_contains("00000021     10  1037394751").click();
        h.run();
        let grid = &h.state().1;
        assert_eq!(grid.cursor, 0x21);
        assert_eq!(grid.full_selection().ranges(&grid.layout()), vec![0x21..0x2B]);
        h.get_by_label("Copy").click();
        // The frame that handles the click carries the copied text.
        let mut copied = Vec::new();
        for _ in 0..4 {
            h.step();
            copied.extend(h.output().platform_output.commands.iter().filter_map(|c| match c {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            }));
        }
        assert_eq!(copied, ["1037394751"]);
        // In 16-bit cells the selection is the whole cells around the text.
        h.state_mut().1.set_mode(DataMode::U16HiLo);
        h.run();
        h.get_by_label_contains("1037394751").click();
        h.run();
        let grid = &h.state().1;
        assert_eq!(grid.full_selection().ranges(&grid.layout()), vec![0x20..0x2C]);
    }

    #[test]
    fn the_filter_the_shortest_length_and_edits_change_the_list() {
        let mut h = harness(sample());
        settle(&mut h);
        h.state_mut().0.filter = "boost".into();
        h.run();
        h.get_by_label("1 of 2 strings");
        assert!(h.query_by_label_contains("1037394751").is_none());
        h.state_mut().0.filter.clear();
        h.state_mut().0.min_len = 4;
        settle(&mut h);
        h.get_by_label("3 strings");
        h.state_mut().1.image.set_byte(0x82, 0);
        settle(&mut h);
        h.get_by_label("2 strings");
        h.state_mut().0.open = false;
        h.run();
        assert!(h.state().0.listing.is_none(), "a closed window keeps no copy of the image");
        assert_eq!(h.state().0.min_len, 4);
    }

    #[test]
    fn the_limit_is_said_in_the_window() {
        let mut h = harness(b"first\0second\0third".to_vec());
        settle(&mut h);
        let (window, grid) = h.state_mut();
        let key = window.key(grid);
        window.listing = Some(Ok(Listing::new(key, grid.image.data().to_vec(), 2)));
        window.matching = None;
        h.run();
        assert!(h.query_by_label_contains("Stopped at 2 strings.").is_some());
        assert_eq!(TextStrings::new(0).min_len, MIN_TEXT_RUN);
        assert_eq!(TextStrings::new(900).min_len, MAX_TEXT_RUN);
    }
}
