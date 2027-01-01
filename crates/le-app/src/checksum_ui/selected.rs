//! Non-mutating correction preview for one block and the checks that read it.
use super::*;
use std::ops::Range;

pub(super) fn parse_ranges(text: &str, len: usize) -> Result<Vec<Range<usize>>, String> {
    let invalid = "Enter inclusive hex ranges in file order, for example 10-1F, 40-55.";
    text.split(',')
        .map(|part| {
            let (lo, hi) = part.split_once('-').ok_or(invalid)?;
            let start = usize::from_str_radix(lo.trim(), 16).map_err(|_| invalid)?;
            let end = usize::from_str_radix(hi.trim(), 16).ok().and_then(|at| at.checked_add(1)).ok_or(invalid)?;
            if start >= end || end > len {
                return Err("The range is reversed or outside the memory.".into());
            }
            Ok(start..end)
        })
        .collect()
}

pub(super) struct Correction {
    proposal: Proposal,
    lines: Vec<String>,
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

impl Snapshot {
    fn selected(&self, id: &str) -> Result<Correction, String> {
        let blocks = &self.blocks;
        let select = blocks.iter().position(|b| b.id == id).ok_or("Block no longer available.")?;
        let mut active = vec![false; blocks.len()];
        active[select] = true;
        let storage: Vec<_> = blocks
            .iter()
            .map(|b| {
                b.storage_range(&self.registry)
                    .filter(|s| !s.is_empty() && s.end <= self.image.len())
                    .ok_or_else(|| format!("Cannot isolate storage for {}. Check its method and offset.", b.name))
            })
            .collect::<Result<_, _>>()?;
        // Include indirect dependants. A provider can also change balancing
        // bytes, so check actual writes again when building the final plan.
        let depends = |from: usize, to: usize| from != to && blocks[to].ranges.iter().any(|s| overlaps(&storage[from], &s.range()));
        let mut queue = vec![select];
        while let Some(from) = queue.pop() {
            for (to, mark) in active.iter_mut().enumerate() {
                if !*mark && depends(from, to) {
                    *mark = true;
                    queue.push(to);
                }
            }
        }
        // Isolate the requested closure. The core uses the same dependency
        // ordering and candidate verification as a full-set correction.
        let order: Vec<_> = blocks.iter().enumerate().filter(|(i, _)| active[*i]).map(|(_, b)| b.clone()).collect();
        for (i, s) in storage.iter().enumerate().filter(|(i, _)| !active[*i]) {
            if storage.iter().enumerate().any(|(j, t)| active[j] && overlaps(s, t)) {
                return Err(format!("Checksum storage overlaps {}. Resolve the overlap before correction.", blocks[i].name));
            }
        }
        let before = checksum::verify(blocks, &self.image, self.original(), &self.registry);
        let image = le_core::Image::new(self.image.clone());
        let (mut proposal, refused) = checksum::propose_correction(&order, &image, self.original(), &self.registry);
        if let Some(r) = refused.first() {
            return Err(r.to_string());
        }
        if proposal.is_empty() {
            return Err("No correction is needed for the selected checks.".into());
        }
        let mut out = self.image.clone();
        let mut lines = Vec::new();
        for patch in &proposal.patches {
            let range = patch.offset..patch.offset + patch.after.len();
            for (i, block) in blocks.iter().enumerate() {
                if !active[i] && (overlaps(&range, &storage[i]) || block.ranges.iter().any(|r| overlaps(&range, &r.range()))) {
                    return Err(format!("This method would also write inside {}. Review the full set instead.", block.name));
                }
            }
            lines.push(format!("0x{:X} · {} → {}", patch.offset, hex(&patch.before), hex(&patch.after)));
            out[range].copy_from_slice(&patch.after);
        }
        let after = checksum::verify(blocks, &out, self.original(), &self.registry);
        for (i, report) in after.iter().enumerate() {
            if active[i] && report.status != Status::Verified {
                return Err(format!("Recheck failed for {} · {}", report.name, report.status.label()));
            }
            let role = if i == select {
                "Selected"
            } else if active[i] {
                "Dependent"
            } else {
                "Unchanged"
            };
            lines.push(format!("{role} · {} · {} → {}", report.name, before[i].status.label(), report.status.label()));
        }
        proposal.label = format!("Correct {} and dependent checks", blocks[select].name);
        Ok(Correction { proposal, lines })
    }
}

impl ChecksumWindow {
    pub(super) fn edit_block(&mut self, id: &str) {
        let Some(block) = self.blocks().into_iter().find(|b| b.id == id) else { return };
        let mut algorithm = block.algorithm.clone();
        let special = block.storage.with_complement && algorithm == Algorithm::MULTIPOINT;
        let complement = if let Algorithm::Sum(spec) = &mut algorithm {
            let old = spec.complement;
            if !special {
                spec.complement = Complement::None;
            }
            old
        } else {
            Complement::None
        };
        let (preset, method) = match &algorithm {
            Algorithm::Routine { id, .. } => (0, Some(id.clone())),
            _ => {
                let Some(index) =
                    presets().iter().enumerate().position(|(i, (_, a))| (i == MULTIPOINT_INDEX) == special && a == &algorithm)
                else {
                    self.problem = Some("This custom checksum has no matching preset. Its definition was left unchanged.".into());
                    return;
                };
                (index, None)
            }
        };
        self.set_clean_form(Form {
            name: block.name.clone(),
            preset,
            method,
            complement,
            order: block.storage.order,
            storage: format!("{:X}", block.storage.offset),
            ranges: block.ranges.iter().map(|r| format!("{:X}-{:X}", r.start, r.end.saturating_sub(1))).collect::<Vec<_>>().join(", "),
            editing: Some(block),
            typed: false,
        });
        self.problem = None;
    }

    pub(super) fn preview_selected(
        &mut self,
        ctx: &egui::Context,
        grid: &HexGrid,
        project: Option<&Project>,
        providers: Providers,
        id: String,
    ) {
        if self.job.is_some() {
            return;
        }
        self.problem = None;
        self.begin_check(grid, project, providers);
        let blocks = self.blocks();
        let registry = providers.registry.checksum_registry_for(routine_ids(&blocks));
        let snapshot = self.snapshot(grid, project, blocks, registry);
        self.job = Some(Job::Selected(spawn(ctx, move || {
            crate::services::extensions::inside(|| snapshot.selected(&id)).unwrap_or_else(|_| Err(STOPPED.to_owned()))
        })));
    }

    pub(super) fn review_selected(&mut self, ctx: &egui::Context, grid: &mut HexGrid, project: Option<&Project>, providers: Providers) {
        let Some(review) = &self.selected else { return };
        let mut choice = None;
        let modal = dialog::modal(ctx, egui::Id::unique("review-one-checksum")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 54.).clamp(240., 540.));
            ui.heading(&review.proposal.label);
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.55).show(ui, |ui| {
                for line in &review.lines {
                    ui.label(line);
                }
            });
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Cancel", true).clicked() {
                    choice = Some(false);
                }
                if dialog::primary(ui, "Apply correction", true).clicked() {
                    choice = Some(true);
                }
            });
        });
        if modal.should_close() {
            choice = Some(false);
        }
        if let Some(apply) = choice
            && let Some(review) = self.selected.take()
            && apply
        {
            self.apply_correction(ctx, grid, project, providers, review.proposal, Vec::new());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_services::ServiceRegistry;

    #[test]
    fn preserve_id_and_preview_only_dependents_in_dependency_order() {
        let mut w = ChecksumWindow::default();
        let block = |name, range, offset| {
            Block::new(name, presets()[0].1.clone(), vec![range], Storage { offset, order: Order::Big, with_complement: false })
        };
        w.file.blocks = vec![block("Dependent", 4..5, 5), block("Selected", 0..2, 4), block("Other", 2..4, 6)];
        let id = w.file.blocks[1].id.clone();
        let mut grid = HexGrid::new(le_core::Image::new(vec![1, 2, 3, 4, 0, 0, 88]));
        let registry = ServiceRegistry::default();
        let names = Default::default();
        let providers = Providers::new(&registry, &names);
        w.edit_block(&id);
        w.form.ranges = "0-2".into();
        w.add_block(&grid, providers, None);
        assert_eq!(w.file.blocks[1].id, id);
        assert_eq!(w.file.blocks[1].ranges[0].end, 3);
        let s = w.snapshot(&grid, None, w.blocks(), registry.checksum_registry_for(vec![]));
        let fix = s.selected(&id).unwrap();
        assert_eq!(&grid.image.data()[4..], &[0, 0, 88]);
        w.apply_correction(&egui::Context::default(), &mut grid, None, providers, fix.proposal, vec![]);
        assert_eq!(&grid.image.data()[4..], &[6, 6, 88]);
        assert_eq!(Summary::of(w.current(&grid).unwrap()).wrong, 1);
        grid.undo();
        assert_eq!(&grid.image.data()[4..], &[0, 0, 88]);
    }
}
