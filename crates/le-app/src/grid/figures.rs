//! Smallest, largest, mean and sum of the selected cells, for the status bar.
//! Worked out once for a selection, the bytes and the way cells are read; the
//! factor and offset are applied when the text is made.
use super::*;
use le_core::stats::Stats;
use std::fmt::Write;
use std::ops::Range;
use std::sync::Arc;

/// More selected bytes than this are only counted, so that dragging and
/// editing stay smooth however much is selected.
const MOST_BYTES: usize = 1 << 20;

/// The figures last worked out, and what they are for.
pub(super) struct Cached {
    ranges: Arc<[Range<usize>]>,
    image: (crate::app::document::ImageSession, u64),
    mode: DataMode,
    signed: bool,
    stats: Option<Stats>,
}

/// What the status bar says about the selection.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Figures {
    /// On the bar, after the count.
    pub line: String,
    pub hover: String,
    /// A word or two in place of figures, which the narrowest bar still has room for.
    pub brief: bool,
}

impl HexGrid {
    /// `None`: too much is selected to add up.
    fn selection_stats(&self) -> Option<Stats> {
        let ranges = self.selected_ranges();
        let image = (self.session, self.image.revision());
        let (mode, signed) = (self.view.mode, self.view.signed);
        let mut cache = self.sel_stats.borrow_mut();
        // The ranges keep their allocation until the selection or the layout changes.
        if let Some(c) = cache.as_ref().filter(|c| Arc::ptr_eq(&c.ranges, &ranges) && (c.image, c.mode, c.signed) == (image, mode, signed))
        {
            return c.stats;
        }
        let bytes: usize = ranges.iter().map(|r| r.len()).sum();
        let stats = (bytes <= MOST_BYTES).then(|| Stats::of(self.image.data(), &ranges, mode, signed));
        *cache = Some(Cached { ranges, image, mode, signed, stats });
        stats
    }

    /// The selected cells' figures in the view's scaling, or `None` without a selection.
    pub(crate) fn selection_figures(&self) -> Option<Figures> {
        self.has_selection().then(|| match self.selection_stats() {
            Some(stats) => figures(&self.view, &stats),
            None => Figures {
                line: "count only".into(),
                hover: format!("Minimum, maximum, mean and sum are worked out for up to {} MiB of selected bytes.", MOST_BYTES >> 20),
                brief: true,
            },
        })
    }
}

fn figures(view: &DataView, s: &Stats) -> Figures {
    let sums = format!("8-bit sum of bytes {:02X}h\n16-bit sum of bytes {:04X}h", s.byte_sum & 0xFF, s.byte_sum & 0xFFFF);
    let left_out = if s.not_numbers > 0 { format!("Left out, not a finite number: {}\n", s.not_numbers) } else { String::new() };
    if s.cells == 0 {
        return Figures { line: "no numbers".into(), hover: format!("{left_out}{sums}"), brief: true };
    }
    let (factor, offset) = if view.scaled() { (view.factor, view.offset) } else { (1.0, 0.0) };
    let cells = s.cells as f64;
    // A negative factor turns the order round.
    let (a, b) = (view.value(s.min), view.value(s.max));
    // Whole numbers for whole cells, as the value readout shows them whatever decimals are set.
    let digits = if view.mode.is_float() || view.scaled() { view.digits() } else { 0 };
    let min = number(a.min(b), digits);
    let max = number(a.max(b), digits);
    let sum = number(s.sum * factor + cells * offset, digits);
    let mean = number(s.sum / cells * factor + offset, digits.max(2));
    let unit = if view.unit.is_empty() { String::new() } else { format!(" {}", view.unit) };
    let mut hover = format!("Minimum {min}{unit}\nMaximum {max}{unit}\nMean {mean}{unit}\nSum {sum}{unit}\n");
    let _ = writeln!(hover, "Unscaled sum {}", number(s.sum, if view.mode.is_float() { 3 } else { 0 }));
    hover.push_str(&left_out);
    hover.push_str(&sums);
    hover.push_str("\nDecimal figures of the current values");
    Figures { line: format!("min {min}, max {max}, mean {mean}, sum {sum}"), hover, brief: false }
}

/// A decimal number, in full while it can be read that way.
fn number(v: f64, digits: usize) -> String {
    if v != 0.0 && (v.abs() >= 1e15 || v.abs() < 0.5 * 10f64.powi(-(digits as i32))) {
        return format!("{v:.2e}");
    }
    format!("{v:.digits$}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(bytes: Vec<u8>, ranges: Vec<Range<usize>>) -> HexGrid {
        let mut g = HexGrid::new(Image::new(bytes));
        g.select_ranges(ranges);
        g
    }

    fn line(g: &HexGrid) -> String {
        g.selection_figures().unwrap().line
    }

    #[test]
    fn figures_follow_the_selection_the_view_and_edits() {
        let mut g = grid(vec![0, 10, 0xFF, 0xFE, 7, 7], vec![0..4]);
        assert_eq!(line(&g), "min 0, max 255, mean 129.75, sum 519");
        g.select_ranges(vec![0..2]);
        assert_eq!(line(&g), "min 0, max 10, mean 5.00, sum 10");
        g.select_ranges(vec![0..4]);
        g.set_mode(DataMode::U16HiLo);
        assert_eq!(line(&g), "min 10, max 65534, mean 32772.00, sum 65544");
        g.view.signed = true;
        assert_eq!(line(&g), "min -2, max 10, mean 4.00, sum 8");
        // The byte order keeps the layout, and must still be noticed.
        g.set_mode(DataMode::U16LoHi);
        assert_eq!(line(&g), "min -257, max 2560, mean 1151.50, sum 2303");
        g.image.set_byte(0, 1);
        assert_eq!(line(&g), "min -257, max 2561, mean 1152.00, sum 2304");
        g.clear_selection();
        assert_eq!(g.selection_figures(), None);
    }

    #[test]
    fn scaling_applies_to_every_figure_and_the_hover_keeps_the_stored_sum() {
        let mut g = grid(vec![10, 20, 0xFF, 0xFF], vec![0..2]);
        g.view.factor = -0.5;
        g.view.offset = 100.0;
        g.view.unit = "kPa".into();
        let f = g.selection_figures().unwrap();
        assert_eq!(f.line, "min 90.0, max 95.0, mean 92.50, sum 185.0");
        for text in ["Minimum 90.0 kPa", "Sum 185.0 kPa", "Unscaled sum 30\n", "8-bit sum of bytes 1Eh", "16-bit sum of bytes 001Eh"] {
            assert!(f.hover.contains(text), "{text}: {}", f.hover);
        }
        g.view.ignore_factor = true;
        assert_eq!(line(&g), "min 10, max 20, mean 15.00, sum 30");
        // Whole cells stay whole whatever decimals are set, and keep their unit, as the value readout does.
        g.view.precision = Some(2);
        let whole = g.selection_figures().unwrap();
        assert_eq!(whole.line, "min 10, max 20, mean 15.00, sum 30");
        assert!(whole.hover.contains("Minimum 10 kPa\n"), "{}", whole.hover);
        g.view.precision = None;
        g.view.ignore_factor = false;
        g.select_ranges(vec![0..4]);
        let hover = g.selection_figures().unwrap().hover;
        assert!(hover.contains("8-bit sum of bytes 1Ch") && hover.contains("16-bit sum of bytes 021Ch"), "{hover}");
    }

    #[test]
    fn floats_without_a_number_are_said_to_be_left_out() {
        let bytes: Vec<u8> = [1.5f32, f32::NAN].iter().flat_map(|f| f.to_be_bytes()).collect();
        let mut g = grid(bytes, vec![0..8]);
        g.set_mode(DataMode::F32HiLo);
        let f = g.selection_figures().unwrap();
        assert_eq!(f.line, "min 1.500, max 1.500, mean 1.500, sum 1.500");
        assert!(f.hover.contains("not a finite number: 1"), "{}", f.hover);
        g.select_ranges(vec![4..8]);
        assert_eq!(line(&g), "no numbers");
    }

    #[test]
    fn a_very_large_selection_is_only_counted() {
        let mut g = grid(vec![1; MOST_BYTES + 1], vec![0..MOST_BYTES]);
        assert!(line(&g).ends_with(&format!("sum {MOST_BYTES}")));
        g.select_ranges(vec![0..MOST_BYTES + 1]);
        assert_eq!(line(&g), "count only");
        assert_eq!(g.selected_cells(), MOST_BYTES + 1);
    }

    #[test]
    fn unchanged_figures_are_not_worked_out_again() {
        let g = grid(vec![3; 64], vec![0..32]);
        line(&g);
        // A mark that only a new calculation would remove.
        g.sel_stats.borrow_mut().as_mut().unwrap().stats.as_mut().unwrap().sum = 1234.0;
        assert!(line(&g).ends_with("sum 1234"));
    }
}
