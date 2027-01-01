//! A sparse index of changed cells. One bit per cell in a populated page,
//! so even a whole-image comparison doesn't allocate an address per byte.
use crate::{app::document::DocumentStamp, grid::HexGrid};
use eframe::egui::{self, RichText};
use le_core::{
    edit::{Patch, Proposal},
    view::DataView,
};
const PAGE: usize = 512;
struct Page {
    base: usize,
    first: usize,
    bits: [u64; PAGE / 64],
}
struct Index {
    stamp: DocumentStamp,
    view: DataView,
    phase: usize,
    threshold: f64,
    pages: Vec<Page>,
    count: usize,
}
fn delta(g: &HexGrid, at: usize) -> Option<f64> {
    let mode = g.view.mode;
    Some(g.view.value(g.image.read(at, mode)?) - g.view.value(g.image.read_baseline(at, mode)?))
}
impl Index {
    fn build(g: &HexGrid, threshold: f64) -> Self {
        let mut out = Self {
            stamp: DocumentStamp::capture(g, None),
            view: g.view.clone(),
            phase: g.first_cell(),
            threshold,
            pages: vec![],
            count: 0,
        };
        let w = g.view.mode.width();
        for (i, (now, was)) in g.image.data()[out.phase.min(g.image.len())..]
            .chunks_exact(w)
            .zip(g.image.baseline()[out.phase.min(g.image.len())..].chunks_exact(w))
            .enumerate()
        {
            if now == was {
                continue;
            }
            if threshold > 0. && !delta(g, out.phase + i * w).is_some_and(|x| x.is_finite() && x.abs() >= threshold) {
                continue;
            }
            let base = i / PAGE * PAGE;
            if out.pages.last().is_none_or(|p| p.base != base) {
                out.pages.push(Page { base, first: out.count, bits: [0; PAGE / 64] });
            }
            out.pages.last_mut().unwrap().bits[(i - base) / 64] |= 1 << (i % 64);
            out.count += 1;
        }
        out
    }
    fn matches(&self, g: &HexGrid, t: f64) -> bool {
        self.stamp.matches(g, None) && self.view == g.view && self.phase == g.first_cell() && self.threshold == t
    }
    fn at(&self, n: usize) -> usize {
        let page = &self.pages[self.pages.partition_point(|p| p.first <= n) - 1];
        let mut k = n - page.first;
        for (i, mut bits) in page.bits.into_iter().enumerate() {
            let used = bits.count_ones() as usize;
            if k < used {
                for _ in 0..k {
                    bits &= bits - 1
                }
                return self.phase + (page.base + i * 64 + bits.trailing_zeros() as usize) * self.view.mode.width();
            }
            k -= used;
        }
        unreachable!("row outside comparison index")
    }
    fn row(&self, cursor: usize) -> Option<usize> {
        let (mut lo, mut hi) = (0, self.count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.at(mid).cmp(&cursor) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(mid),
            }
        }
        None
    }
}
#[derive(Default)]
pub(super) struct Cells {
    threshold: f64,
    index: Option<Index>,
    followed: Option<usize>,
}

fn restore(g: &mut HexGrid, at: usize) {
    let range = at..at + g.view.mode.width();
    let run = Patch { offset: at, before: g.image.data()[range.clone()].to_vec(), after: g.image.baseline()[range].to_vec() };
    g.commit(Proposal {
        label: format!("Restore {} at {at:X}h", g.image.baseline_label()),
        patches: vec![run],
        cells: 1,
        clamped: 0,
        merge_key: None,
    });
}

impl Cells {
    pub(super) fn show(&mut self, ui: &mut egui::Ui, g: &mut HexGrid) {
        ui.horizontal(|ui| {
            let label = ui.label("Minimum absolute change");
            ui.add(egui::DragValue::new(&mut self.threshold).range(0.0..=f64::MAX).speed(0.1)).labelled_by(label.id);
            if ui.small_button("Clear").clicked() {
                self.threshold = 0.;
            }
        });
        if self.index.as_ref().is_none_or(|x| !x.matches(g, self.threshold)) {
            self.index = Some(Index::build(g, self.threshold));
            self.followed = None;
        }
        let idx = self.index.as_ref().unwrap();
        ui.weak(format!("{} whole cells shown · filter affects this list only", idx.count));
        let here = idx.row(g.align(g.cursor));
        let h = ui.spacing().interact_size.y.max(ui.text_style_height(&egui::TextStyle::Monospace) + 4.);
        let mut area = egui::ScrollArea::vertical().id_salt("difference-cells").auto_shrink([false, false]);
        if let Some(row) = here
            && here != self.followed
        {
            area = area.vertical_scroll_offset(row.saturating_sub(3) as f32 * (h + ui.spacing().item_spacing.y));
            self.followed = here;
        }
        let mut action = None;
        area.show_rows(ui, h, idx.count, |ui, rows| {
            for n in rows {
                let at = idx.at(n);
                let mode = g.view.mode;
                let was = g.view.format_value(g.image.read_baseline(at, mode).unwrap());
                let now = g.view.format_value(g.image.read(at, mode).unwrap());
                let line = format!("{at:08X}   {was} → {now}    Δ {:+}", delta(g, at).unwrap());
                ui.horizontal(|ui| {
                    if ui.small_button("Restore").on_hover_text(format!("Restore this cell from {}", g.image.baseline_label())).clicked() {
                        action = Some((at, true));
                    }
                    if ui
                        .add(egui::Button::selectable(here == Some(n), RichText::new(&line).monospace()).truncate())
                        .on_hover_text(&line)
                        .clicked()
                    {
                        action = Some((at, false));
                    }
                });
            }
        });
        if let Some((at, write)) = action {
            if write {
                restore(g, at);
            } else {
                g.jump(at);
                g.select_ranges(vec![at..at + g.view.mode.width()]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::{DataMode, Image};
    #[test]
    fn filter_and_restore_one_cell_against_reference_without_touching_neighbour() {
        let mut im = Image::with_baseline(vec![80, 80], vec![100, 91]).unwrap();
        im.set_sources(&[80, 80], vec![90, 90], true);
        let mut g = HexGrid::new(im);
        g.view.mode = DataMode::U8;
        let x = Index::build(&g, 5.);
        assert_eq!(x.count, 1);
        assert_eq!(x.row(0), Some(0));
        assert_eq!(x.row(1), None);
        assert_eq!(g.diffs().bytes(), 2);
        restore(&mut g, x.at(0));
        assert!(!x.matches(&g, 5.));
        assert_eq!(g.image.data(), [90, 91]);
        assert_eq!(g.diffs().bytes(), 1);
        g.undo();
        assert_eq!(g.image.data(), [100, 91]);
    }
    #[test]
    fn sparse_index_handles_pages_and_word_boundaries() {
        let mut now = vec![0; 2048];
        let changed = [1, 63, 64, 511, 512, 513, 2000];
        for i in changed {
            now[i] = 3;
        }
        let mut g = HexGrid::new(Image::with_baseline(vec![0; 2048], now).unwrap());
        g.view.mode = DataMode::U8;
        let x = Index::build(&g, 0.);
        for (row, i) in changed.into_iter().enumerate() {
            assert_eq!(x.at(row), i);
            assert_eq!(x.row(i), Some(row));
        }
    }
}
