//! Scripted, self-timing run used to check the spike against the SPEC3 §15
//! responsiveness targets. Started with `--bench <out.json>`.

use std::time::{Duration, Instant};

use le_core::DataMode;

use crate::grid::HexGrid;
use crate::plot::Plot2D;

#[derive(Clone, Copy)]
enum Step {
    Warmup,
    /// Continuous pixel scroll, as a held wheel or scrollbar drag.
    Scroll8,
    /// One cursor move per frame with the view following.
    CursorDown,
    PageDown,
    /// A go-to or bookmark jump to a far-off place every frame, every fourth one back again.
    Jump,
    /// Same scroll in 16-bit mode: every cell string differs, so the text cache is cold.
    Scroll16,
    /// 16-bit signed decimal with a factor: every cell is formatted as a number.
    Scroll16Dec,
    /// Scroll with one column of the whole file selected (half a million ranges).
    ScrollColumnSelected,
    /// Scroll with 32 columns: twice the cells on screen.
    Scroll8Wide,
    /// Plot showing 2,048 cells, grid scrolling: the plot follows and re-reduces every frame.
    PlotFollowScroll,
    /// Plot showing 2,048 cells, cursor stepping one row per frame.
    PlotCursor,
    /// Plot showing a quarter of the file and panning: a large reduction every frame.
    PlotPanQuarter,
    /// Plot zooming in and out around its middle, between 64 cells and the whole file.
    PlotZoom,
    /// Plot over a quarter of the file, panning, with one column of the whole file
    /// selected: the selection is redrawn over a new window every frame.
    PlotPanColumnSelected,
    /// An edit every frame (+1 on 64 cells somewhere new) while scrolling: the
    /// differences and the overview ticks are worked out again every frame.
    /// Last, so the edits do not touch the earlier steps; all undone at the end.
    EditWithDiffs,
}

const SCRIPT: &[(Step, &str, usize)] = &[
    (Step::Warmup, "warmup", 60),
    (Step::Scroll8, "scroll_8bit_16col", 600),
    (Step::CursorDown, "cursor_down", 400),
    (Step::PageDown, "page_down", 300),
    (Step::Jump, "goto_jump", 400),
    (Step::Scroll16, "scroll_16bit_16col", 600),
    (Step::Scroll16Dec, "scroll_16bit_signed_decimal_factor", 600),
    (Step::ScrollColumnSelected, "scroll_with_whole_column_selected", 600),
    (Step::Scroll8Wide, "scroll_8bit_32col", 600),
    (Step::PlotFollowScroll, "plot_follow_scroll", 600),
    (Step::PlotCursor, "plot_cursor_down", 400),
    (Step::PlotPanQuarter, "plot_pan_quarter_file", 600),
    (Step::PlotZoom, "plot_zoom_sweep", 600),
    (Step::PlotPanColumnSelected, "plot_pan_quarter_with_column_selected", 600),
    // 600 frames: the step undoes everything on its last frame.
    (Step::EditWithDiffs, "edit_every_frame_with_differences", 600),
];

#[derive(Default)]
struct Samples {
    ui_ms: Vec<f64>,
    /// eframe's whole-frame CPU time: UI plus tessellation and render submission, no vsync wait.
    frame_cpu_ms: Vec<f64>,
    interval_ms: Vec<f64>,
}

pub struct Bench {
    out_path: String,
    step: usize,
    frame_in_step: usize,
    samples: Vec<Samples>,
    last_frame: Option<Instant>,
    pub done: bool,
}

pub struct OpenTimings {
    pub source: String,
    pub bytes: usize,
    pub load_ms: f64,
    pub first_ui_ms: f64,
    pub interactive_ms: f64,
    /// eframe called us: the window and GPU are ready. Before this is not our code.
    pub app_created_ms: f64,
    /// Our own work in the first frame.
    pub first_frame_ms: f64,
    pub vsync: bool,
}

impl Bench {
    pub fn new(out_path: String) -> Self {
        Self {
            out_path,
            step: 0,
            frame_in_step: 0,
            samples: SCRIPT.iter().map(|_| Samples::default()).collect(),
            last_frame: None,
            done: false,
        }
    }

    /// Apply this frame's scripted input. Call before the grid is painted.
    pub fn drive(&mut self, grid: &mut HexGrid, plot: &mut Plot2D, show_plot: &mut bool) {
        if self.done {
            return;
        }
        let (step, _, _) = SCRIPT[self.step];
        if self.frame_in_step == 0 {
            grid.set_view(le_core::view::DataView::default());
            match step {
                Step::Warmup
                | Step::Scroll8
                | Step::CursorDown
                | Step::PageDown
                | Step::Jump
                | Step::ScrollColumnSelected
                | Step::EditWithDiffs => {
                    grid.set_mode(DataMode::U8);
                    grid.set_columns(16);
                }
                Step::Scroll16 => {
                    grid.set_mode(DataMode::U16HiLo);
                    grid.set_columns(16);
                }
                Step::Scroll16Dec => {
                    grid.set_view(le_core::view::DataView {
                        mode: DataMode::U16HiLo,
                        signed: true,
                        base: le_core::view::Base::Decimal,
                        factor: 0.01,
                        ..Default::default()
                    });
                    grid.set_columns(16);
                }
                Step::Scroll8Wide => {
                    grid.set_mode(DataMode::U8);
                    grid.set_columns(32);
                }
                Step::PlotFollowScroll | Step::PlotCursor | Step::PlotPanQuarter | Step::PlotZoom | Step::PlotPanColumnSelected => {
                    grid.set_mode(DataMode::U16HiLo);
                    grid.set_columns(16);
                }
            }
            grid.scroll_px = 0.0;
            grid.move_cursor(0, false);
            if let Step::PlotPanColumnSelected = step {
                grid.sel.mode = le_core::selection::Mode::Columns;
                grid.sel.blocks.push(le_core::selection::Block { a: 6, b: 6 });
            }
            if let Step::ScrollColumnSelected = step {
                grid.set_mode(DataMode::U8);
                grid.set_columns(16);
                grid.sel.mode = le_core::selection::Mode::Columns;
                grid.sel.blocks.push(le_core::selection::Block { a: 3, b: 3 });
            }
            // The grid-only phases keep the plot hidden so they stay comparable with earlier runs.
            *show_plot = matches!(
                step,
                Step::PlotFollowScroll | Step::PlotCursor | Step::PlotPanQuarter | Step::PlotZoom | Step::PlotPanColumnSelected
            );
            plot.start = 0;
            plot.span_cells = match step {
                Step::PlotPanQuarter | Step::PlotPanColumnSelected => grid.image.len() / grid.view.mode.width() / 4,
                _ => 2048,
            };
        }
        match step {
            Step::Warmup => {}
            // A non-integer step so rows land on fractional pixel positions.
            Step::Scroll8
            | Step::Scroll16
            | Step::Scroll16Dec
            | Step::ScrollColumnSelected
            | Step::Scroll8Wide
            | Step::PlotFollowScroll => grid.scroll_by(53.7),
            Step::PlotPanQuarter | Step::PlotPanColumnSelected => plot.pan_cells(plot.span_cells as f64 / 400.0, grid),
            Step::PlotZoom => {
                // In for 150 frames, out for 150, twice. 6% per frame is a brisk wheel.
                let zoom_in = (self.frame_in_step / 150) % 2 == 1;
                plot.zoom(if zoom_in { 1.0 / 1.06 } else { 1.06 }, 0.5, grid);
            }
            Step::CursorDown | Step::PlotCursor => {
                let next = grid.cursor as i64 + grid.bytes_per_row() as i64;
                grid.move_cursor(next, false);
            }
            Step::Jump => {
                if self.frame_in_step % 4 == 3 {
                    grid.back();
                } else {
                    // A fixed sequence spread over the whole file.
                    let n = self.frame_in_step as u64;
                    let target = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) % grid.image.len().max(1) as u64;
                    grid.jump(target as usize);
                }
            }
            Step::PageDown => {
                let next = grid.cursor as i64 + (grid.visible_rows() * grid.bytes_per_row()) as i64;
                grid.move_cursor(next, false);
            }
            Step::EditWithDiffs => {
                grid.scroll_by(53.7);
                let n = self.frame_in_step as u64;
                let at = (n.wrapping_mul(0x9E37_79B9_7F4A_7C15) % (grid.image.len() as u64 - 64)) as usize;
                grid.sel.clear();
                grid.sel.add_cells(vec![at..at + 64]);
                grid.run_op(le_core::edit::Op::Step(1), le_core::edit::Source::Current);
                grid.sel.clear();
                if self.frame_in_step + 1 == 600 {
                    while grid.changes.can_undo() {
                        grid.undo();
                    }
                }
            }
        }
    }

    /// Record one frame. `ui_time` is the time spent building and painting the UI.
    pub fn record(&mut self, frame_start: Instant, ui_time: Duration, prev_frame_cpu: Option<f32>) {
        if self.done {
            return;
        }
        let s = &mut self.samples[self.step];
        s.ui_ms.push(ui_time.as_secs_f64() * 1e3);
        // Reported one frame late; skip the first of a step so it belongs to this phase.
        if let (Some(cpu), true) = (prev_frame_cpu, self.frame_in_step > 0) {
            s.frame_cpu_ms.push(cpu as f64 * 1e3);
        }
        if let Some(prev) = self.last_frame {
            // Skip the first interval of a step: it spans the mode/column change.
            if self.frame_in_step > 0 {
                s.interval_ms.push(frame_start.duration_since(prev).as_secs_f64() * 1e3);
            }
        }
        self.last_frame = Some(frame_start);
        self.frame_in_step += 1;
        if self.frame_in_step >= SCRIPT[self.step].2 {
            self.step += 1;
            self.frame_in_step = 0;
            if self.step >= SCRIPT.len() {
                self.done = true;
            }
        }
    }

    pub fn write_report(&self, open: &OpenTimings, grid: &HexGrid, plot: &Plot2D) -> std::io::Result<()> {
        // Find-all on a fixed 4-byte pattern taken from the image, best of 5 (SPEC3 §15).
        let data = grid.image.data();
        let at = data.len() / 3;
        let pattern: Vec<u8> = data[at..(at + 4).min(data.len())].to_vec();
        let mut find_ms = Vec::new();
        let mut hits = 0;
        for _ in 0..5 {
            let t = Instant::now();
            hits = grid.image.find_all(&pattern).len();
            find_ms.push(t.elapsed().as_secs_f64() * 1e3);
        }
        // A dense case: a single common byte matches a large share of the image.
        let t = Instant::now();
        let dense_hits = grid.image.find_all(&[0xFF]).len();
        let dense_ms = t.elapsed().as_secs_f64() * 1e3;

        let mut j = String::new();
        j.push_str("{\n");
        j.push_str(&format!("  \"source\": {:?},\n", open.source));
        j.push_str(&format!("  \"bytes\": {},\n", open.bytes));
        j.push_str(&format!("  \"vsync\": {},\n", open.vsync));
        j.push_str(&format!("  \"build\": {:?},\n", if cfg!(debug_assertions) { "debug" } else { "release" }));
        j.push_str(&format!("  \"os\": {:?},\n", std::env::consts::OS));
        j.push_str("  \"open\": {\n");
        j.push_str(&format!("    \"load_ms\": {:.2},\n", open.load_ms));
        j.push_str(&format!("    \"window_and_gpu_ready_ms\": {:.2},\n", open.app_created_ms));
        j.push_str(&format!("    \"first_frame_ui_ms\": {:.2},\n", open.first_frame_ms));
        j.push_str(&format!("    \"first_ui_built_ms\": {:.2},\n", open.first_ui_ms));
        j.push_str(&format!("    \"interactive_ms\": {:.2}\n", open.interactive_ms));
        j.push_str("  },\n");
        j.push_str("  \"find_all\": {\n");
        j.push_str(&format!("    \"pattern_len\": {},\n", pattern.len()));
        j.push_str(&format!("    \"hits\": {hits},\n"));
        j.push_str(&format!("    \"best_ms\": {:.3},\n", find_ms.iter().cloned().fold(f64::MAX, f64::min)));
        j.push_str(&format!("    \"worst_ms\": {:.3},\n", find_ms.iter().cloned().fold(0.0, f64::max)));
        j.push_str(&format!("    \"dense_single_byte_hits\": {dense_hits},\n"));
        j.push_str(&format!("    \"dense_single_byte_ms\": {dense_ms:.3},\n"));
        // A pattern that is almost certainly absent: the cost of one full pass.
        let t = Instant::now();
        let absent_hits = grid.image.find_all(&[0xDE, 0xAD, 0xBE, 0xEF, 0x13, 0x37, 0xC0, 0xDE]).len();
        let absent_ms = t.elapsed().as_secs_f64() * 1e3;
        j.push_str(&format!("    \"absent_8byte_hits\": {absent_hits},\n"));
        j.push_str(&format!("    \"absent_8byte_ms\": {absent_ms:.3}\n"));
        j.push_str("  },\n");
        // Each kind of find pattern over the whole image, 16-bit HiLo cells (SPEC3 §15: < 150 ms).
        j.push_str("  \"find_patterns_16bit\": {\n");
        let view = le_core::view::DataView { mode: DataMode::U16HiLo, ..Default::default() };
        let patterns: [(&str, le_core::find::Kind, &str); 7] = [
            ("exact_bytes", le_core::find::Kind::Hex, "12 34 ?? 56"),
            ("alternatives", le_core::find::Kind::Hex, "11/22/33 44"),
            ("nibble_wildcards", le_core::find::Kind::Hex, "??3? ?? 0?"),
            ("range", le_core::find::Kind::Hex, ">1000<1200 ? ?"),
            ("dense_range", le_core::find::Kind::Hex, "<10"),
            ("decimal_tolerance", le_core::find::Kind::Decimal, "1000 ? 2000"),
            ("text_ignoring_case", le_core::find::Kind::Text, "bosch"),
        ];
        for (i, (name, kind, text)) in patterns.iter().enumerate() {
            // Tolerance only on the decimal pattern: elsewhere it would turn exact cells into ranges.
            let tol = if *kind == le_core::find::Kind::Decimal { 50.0 } else { 0.0 };
            let q =
                le_core::find::Query { text: text.to_string(), kind: *kind, tolerance_down: tol, tolerance_up: tol, ..Default::default() };
            let c = le_core::find::compile(&q, &view).expect("bench patterns compile");
            let t = Instant::now();
            let found = le_core::find::find_all(&c, data, &le_core::find::Scope::default(), 200_000);
            let ms = t.elapsed().as_secs_f64() * 1e3;
            let comma = if i + 1 < patterns.len() { "," } else { "" };
            j.push_str(&format!(
                "    \"{name}\": {{ \"ms\": {ms:.3}, \"hits\": {}, \"truncated\": {} }}{comma}\n",
                found.starts.len(),
                found.truncated
            ));
        }
        j.push_str("  },\n");
        // Worst case for the plot's reduction: the whole image in every mode, uncached.
        j.push_str("  \"reduce_whole_image_ms\": {\n");
        let modes = [DataMode::U8, DataMode::U16HiLo, DataMode::U32LoHi, DataMode::F32HiLo];
        for (i, mode) in modes.iter().enumerate() {
            let cells = data.len() / mode.width();
            let t = Instant::now();
            let n = le_core::min_max_buckets(data, 0, cells, *mode, false, 1200).len();
            let ms = t.elapsed().as_secs_f64() * 1e3;
            assert!(n > 0);
            j.push_str(&format!("    {:?}: {ms:.3}{}\n", mode.label(), if i + 1 < modes.len() { "," } else { "" }));
        }
        j.push_str("  },\n");
        j.push_str(&format!("  \"plot_reductions\": {},\n", plot.cache_builds));
        j.push_str("  \"phases\": [\n");
        for (i, ((_, name, _), s)) in SCRIPT.iter().zip(&self.samples).enumerate() {
            let ui = stats(&s.ui_ms);
            let cpu = stats(&s.frame_cpu_ms);
            let iv = stats(&s.interval_ms);
            j.push_str(&format!(
                "    {{ \"name\": {name:?}, \"frames\": {}, \"ui_ms\": {}, \"frame_cpu_ms\": {}, \"frame_interval_ms\": {}, \"fps_mean\": {:.1} }}{}\n",
                s.ui_ms.len(),
                ui.json(),
                cpu.json(),
                iv.json(),
                if iv.mean > 0.0 { 1000.0 / iv.mean } else { 0.0 },
                if i + 1 < SCRIPT.len() { "," } else { "" }
            ));
        }
        j.push_str("  ]\n}\n");
        std::fs::write(&self.out_path, j)
    }
}

struct Stats {
    mean: f64,
    p50: f64,
    p95: f64,
    p99: f64,
    max: f64,
    /// Which sample was the slowest (for ui_ms, the frame number within the step).
    max_at: usize,
}

impl Stats {
    fn json(&self) -> String {
        format!(
            "{{ \"mean\": {:.3}, \"p50\": {:.3}, \"p95\": {:.3}, \"p99\": {:.3}, \"max\": {:.3}, \"max_at\": {} }}",
            self.mean, self.p50, self.p95, self.p99, self.max, self.max_at
        )
    }
}

fn stats(values: &[f64]) -> Stats {
    if values.is_empty() {
        return Stats { mean: 0.0, p50: 0.0, p95: 0.0, p99: 0.0, max: 0.0, max_at: 0 };
    }
    let max_at = (0..values.len()).max_by(|&a, &b| values[a].total_cmp(&values[b])).unwrap_or(0);
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let pick = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
    Stats {
        mean: v.iter().sum::<f64>() / v.len() as f64,
        p50: pick(0.50),
        p95: pick(0.95),
        p99: pick(0.99),
        max: *v.last().unwrap(),
        max_at,
    }
}

#[cfg(test)]
mod tests {
    use super::stats;

    #[test]
    fn percentiles() {
        let v: Vec<f64> = (1..=100).map(|x| x as f64).collect();
        let s = stats(&v);
        assert_eq!(s.max, 100.0);
        assert_eq!(s.p50, 51.0);
        assert_eq!(s.p95, 95.0);
        assert!((s.mean - 50.5).abs() < 1e-9);
        assert_eq!(stats(&[]).max, 0.0);
    }
}
