//! Writing a map's values into the other file, from the bar.
//!
//! Quick map transfer uses the same logical cells and references as the
//! reviewed transfer (`le_core::transfer`, the engine behind Import changes).
//! Only explicit selections and difference runs are raw bytes.
//!
//! * [`Link::pair`] finds the donor map (under the cursor of the side copied
//!   from) and the recipient (the map the maps view matched it with, or, without
//!   the maps view, the one at the aligned address). A donor with no recipient
//!   is not guessed at: the box's **Transfer map structure** makes one first
//!   (see `windows/transfer.rs`).
//! * [`Link::transfer_pairs`] builds one plan for any number of pairs with the
//!   box's choices (`transfer::plan_options`) and commits it as **one undo
//!   step** in the receiving grid. A pair the plan cannot carry over is counted
//!   in the note; with one pair, it is an error, with its reason. Checksum
//!   storage on either side is refused, and clipped values are refused (review
//!   them in Import changes).
//! * [`Link::transfer_maps`] is the entry for a list of maps (the map lists'
//!   multi-select; it also takes the maps that had no partner, to count
//!   and name them with the ones the plan skips); [`Link::transfer_apply`] is the one for the map under the
//!   cursor.
use super::held::{self, Held, Outcome};
use super::map_state::describe_skipped;
use super::{Link, Pane, SideInput, Storage, Tools, Transfer, TransferSettings, protection};
use le_core::Image;
use le_core::compare::How;
use le_core::maps::MapDef;
use le_core::transfer::{self, Mode, PlanItem};

/// What a transfer did: the note, the cells written, and the copy itself when
/// it waits for the checksum coverage review instead.
pub(super) type Carried = (String, usize, Option<Held>);

struct Pair<'a> {
    donor: MapDef,
    recipient: MapDef,
    source: &'a SideInput,
    target: &'a SideInput,
}

/// The one map of `source` with a cell at `cursor`, and the one map of
/// `target` defined at the same address moved by `shift`: their indices. None
/// means the cursor is outside every map.
fn aligned(source: &SideInput, target: &SideInput, shift: i64, cursor: usize) -> Option<Result<(usize, usize), String>> {
    let ambiguous = || Err("Several definitions overlap. Select the intended pair in Compare maps.".to_owned());
    let mut maps = source.maps.iter().enumerate().filter(|(_, m)| m.contains_cell_byte(cursor));
    let Some((donor, map)) = maps.next() else {
        return source
            .maps
            .iter()
            .any(|m| m.extent().contains(&cursor))
            .then(|| Err("The cursor is on map padding. Choose a value or explicitly select raw bytes.".to_string()));
    };
    if maps.next().is_some() {
        return Some(ambiguous());
    }
    let address = map.address.checked_add_signed(shift);
    let mut targets = target.maps.iter().enumerate().filter(|(_, m)| Some(m.address) == address);
    let Some((recipient, _)) = targets.next() else {
        return Some(Err("No defined map at the aligned address. Review the pair in Compare maps.".into()));
    };
    if targets.next().is_some() {
        return Some(ambiguous());
    }
    Some(Ok((donor, recipient)))
}

impl Link {
    /// None means the cursor is outside a map. A rejected map must never
    /// fall back to copying a raw difference through the same cells.
    fn pair<'a>(&'a self, from: usize, cursor: usize, tools: Option<&'a Tools>) -> Option<Result<Pair<'a>, String>> {
        let ambiguous = || Err("Several definitions overlap. Select the intended pair in Compare maps.".to_owned());
        let owns_cell = |m: &MapDef| m.contains_cell_byte(cursor);
        let gap = || Err("The cursor is on map padding. Choose a value or explicitly select raw bytes.".to_string());
        if let Some(t) = tools {
            let sides = t.maps.sides();
            let mut on_padding = false;
            let mut pairs = t.maps.rows().iter().filter(|r| r.comparable()).filter_map(|r| {
                let a = sides.a.maps.get(r.row.a)?;
                if from == t.home && !owns_cell(a) {
                    return None;
                }
                if from != t.home {
                    let target = r.row.b?;
                    // Only inferred locations borrow A's footprint. For a
                    // defined B the strides and storage belong to B itself.
                    let range = if let Some(i) = target.map {
                        sides.b.maps.get(i)?.extent()
                    } else {
                        let at = target.address as usize;
                        at..at.saturating_add(a.extent().len())
                    };
                    if !range.contains(&cursor) {
                        return None;
                    }
                }
                let b = t.maps.b_map(r)?;
                if from != t.home && !owns_cell(&b) {
                    on_padding = true;
                    return None;
                }
                Some(if from == t.home {
                    Pair { donor: a.clone(), recipient: b, source: &sides.a, target: &sides.b }
                } else {
                    Pair { donor: b, recipient: a.clone(), source: &sides.b, target: &sides.a }
                })
            });
            let first = pairs.next();
            if pairs.next().is_some() {
                return Some(ambiguous());
            }
            if let Some(pair) = first {
                return Some(Ok(pair));
            }
            let (source, target) = if from == t.home { (&sides.a, &sides.b) } else { (&sides.b, &sides.a) };
            if source.maps.iter().any(owns_cell) {
                // The maps view has no partner for it. Where it also has no
                // opinion (nothing matched, nothing picked), the definition at
                // the aligned address stands, as it does without the maps view.
                let unreviewed = "No unambiguous compatible pair. Review the map in Compare maps.";
                return Some(match aligned(source, target, self.shift(from), cursor) {
                    Some(Ok((donor, recipient))) => {
                        let a = if from == t.home { donor } else { recipient };
                        let undecided = t.maps.rows().iter().any(|r| r.row.a == a && !r.picked && matches!(r.row.how, How::NotFound));
                        if undecided {
                            Ok(Pair { donor: source.maps[donor].clone(), recipient: target.maps[recipient].clone(), source, target })
                        } else {
                            Err(unreviewed.into())
                        }
                    }
                    _ => Err(unreviewed.into()),
                });
            }
            return (on_padding || source.maps.iter().any(|m| m.extent().contains(&cursor))).then(gap);
        }
        // Without the maps view there is no search or inference. Use only
        // existing definitions at the exact addresses the operator aligned.
        let sides = self.definitions.as_ref()?;
        let (source, target) = (&sides[from], &sides[1 - from]);
        Some(aligned(source, target, self.shift(from), cursor)?.map(|(donor, recipient)| Pair {
            donor: source.maps[donor].clone(),
            recipient: target.maps[recipient].clone(),
            source,
            target,
        }))
    }

    /// The map under the cursor of side `from`, as the Transfer box's settings say.
    pub(super) fn map_copy(
        &self,
        from: usize,
        panes: &mut [Pane; 2],
        tools: Option<&Tools>,
        storage: &Storage,
        settings: &TransferSettings,
    ) -> Option<Result<Carried, String>> {
        let pair = self.pair(from, panes[from].grid.cursor, tools)?;
        Some(pair.and_then(|pair| {
            let Pair { donor, recipient, source, target } = pair;
            self.transfer_pairs(from, &[(donor, recipient)], &[], (source, target), settings, panes, storage)
        }))
    }

    /// Carry several maps over at once, one undo step in the receiving window,
    /// with the same settings for each. A map that cannot be carried over (no
    /// matching map, other units, axes that differ) is counted in the note, not
    /// the cause of the rest being left out. `from` is the side the maps are
    /// read from; each pair is the donor there and the recipient in the other.
    ///
    /// `left_out` are selected maps that had no partner, `(name, reason)`: they
    /// are counted and named in the note with the ones the plan itself skips.
    pub fn transfer_maps(
        &mut self,
        from: usize,
        pairs: &[MapPair],
        left_out: &[(String, String)],
        settings: &TransferSettings,
        panes: &mut [Pane; 2],
        tools: Option<&Tools>,
    ) -> Result<String, String> {
        self.copied = None;
        let to = 1 - from;
        if !panes[to].writable {
            let e = format!("{} is read-only, so nothing can be copied into it.", panes[to].title);
            self.note = Some(e.clone());
            return Err(e);
        }
        self.read(panes);
        let storage = match self.locations.as_ref().or_else(|| tools.map(|t| &t.locations)) {
            Some(roots) => protection::read(roots, &self.registry),
            None => Ok(Storage::default()),
        };
        let result = storage.and_then(|storage| {
            let sides = match tools {
                Some(t) => {
                    let sides = t.maps.sides();
                    if from == t.home { (&sides.a, &sides.b) } else { (&sides.b, &sides.a) }
                }
                None => {
                    let sides = self.definitions.as_ref().ok_or_else(|| "The maps of both projects are not read yet.".to_string())?;
                    (&sides[from], &sides[to])
                }
            };
            let pairs: Vec<(MapDef, MapDef)> = pairs.iter().map(|p| (p.donor.clone(), p.recipient.clone())).collect();
            self.transfer_pairs(from, &pairs, left_out, sides, settings, panes, &storage)
        });
        match result {
            Ok(carried) => {
                let (note, cells) = self.carried(carried);
                self.copied = Some(cells);
                self.note = Some(note.clone());
                Ok(note)
            }
            Err(e) => {
                self.note = Some(format!("Map copy stopped. {e}"));
                Err(e)
            }
        }
    }

    /// The map under the cursor of `from`, with the choices of the Transfer
    /// values box. The result is in `note` and `copied`.
    pub fn transfer_apply(&mut self, from: usize, settings: &TransferSettings, mut panes: [Pane; 2], tools: Option<&Tools>) {
        let panes = &mut panes;
        self.copied = None;
        let to = 1 - from;
        if !panes[to].writable {
            self.note = Some(format!("{} is read-only, so nothing can be copied into it.", panes[to].title));
            return;
        }
        self.read(panes);
        let storage = match self.locations.as_ref().or_else(|| tools.map(|t| &t.locations)) {
            Some(roots) => match protection::read(roots, &self.registry) {
                Ok(ranges) => ranges,
                Err(e) => {
                    self.note = Some(e);
                    return;
                }
            },
            None => Storage::default(),
        };
        match self.map_copy(from, panes, tools, &storage, settings) {
            Some(Ok(carried)) => {
                let (note, cells) = self.carried(carried);
                self.copied = Some(cells);
                self.note = Some(note);
            }
            Some(Err(e)) => self.note = Some(format!("Map copy stopped. {e}")),
            None => self.note = Some(format!("Nothing to copy: put the cursor in a map of {} first", panes[from].title)),
        }
    }

    /// The note and the cells written, keeping a copy that waits.
    pub(super) fn carried(&mut self, (note, cells, held): Carried) -> (String, usize) {
        if held.is_some() {
            self.held = held;
            self.held_moved = true;
        }
        (note, cells)
    }

    /// The donor/recipient pairs of `from`, carried over as one proposal.
    fn transfer_pairs(
        &self,
        from: usize,
        pairs: &[(MapDef, MapDef)],
        left_out: &[(String, String)],
        (source, target): (&SideInput, &SideInput),
        settings: &TransferSettings,
        panes: &mut [Pane; 2],
        storage: &Storage,
    ) -> Result<Carried, String> {
        let to = 1 - from;
        if !settings.values {
            return Ok((String::new(), 0, None));
        }
        for (donor, recipient) in pairs {
            for (map, i) in [(donor, from), (recipient, to)] {
                if !storage[i].is_empty() && map.cell_ranges().into_iter().any(|r| protection::hit(&storage[i], r)) {
                    return Err(protection::REFUSAL.into());
                }
            }
        }
        let (options, needs_original) = super::transfer::plan_options(self.transfer, settings);
        let mode = options.mode;
        let description = match self.transfer {
            Transfer::Absolute => "as values",
            Transfer::Difference => "as a difference from Original onto target Original",
            Transfer::Percent => "as a percentage of Original onto target Original",
        };
        let items: Vec<PlanItem> =
            pairs.iter().map(|(donor, recipient)| PlanItem { donor, recipient: Some(recipient), options: options.clone() }).collect();
        let original = |input: &SideInput, i: usize, wanted: bool| -> Result<_, String> {
            let current = &panes[i].grid.image;
            if !wanted {
                return Ok(None);
            }
            let bytes = input
                .reference
                .as_ref()
                .filter(|r| !input.reference_is_other_side && r.len() == current.len())
                .ok_or_else(|| format!("{} has no matching Original.", input.title))?;
            Ok(Some(Image::new(bytes.to_vec())))
        };
        let d = original(source, from, needs_original)?;
        let r = original(target, to, mode != Mode::Absolute)?;
        let sides = transfer::Sides {
            donor_original: d.as_ref().unwrap_or(&panes[from].grid.image),
            donor_edited: &panes[from].grid.image,
            recipient_original: r.as_ref().unwrap_or(&panes[to].grid.image),
            recipient_current: &panes[to].grid.image,
        };
        let plan = transfer::plan(&items, &sides, &target.maps);
        let named = |i: usize| pairs.get(i).map_or(String::new(), |p| p.0.name.clone());
        if pairs.len() == 1
            && let Some(skipped) = plan.skipped.first()
        {
            return Err(format!("{}. Review the pair in Import changes.", skipped.reason));
        }
        // The maps the plan left out, with its reasons, for the note.
        let mut all_left_out = left_out.to_vec();
        all_left_out.extend(plan.skipped.iter().map(|s| (named(s.index), s.reason.to_string())));
        let left_out = describe_skipped(&all_left_out);
        if plan.planned.is_empty() {
            let why = if left_out.is_empty() { "Nothing to carry over".to_string() } else { left_out.clone() };
            return Err(format!("None of the {} maps could be carried over. {why}.", pairs.len()));
        }
        let mut proposal = plan.proposal;
        if proposal.clamped > 0 {
            return Err("Values would be clipped. Review them in Import changes.".into());
        }
        let skipped = all_left_out.len();
        let names = plan.planned.iter().map(|p| p.donor_name.clone()).collect::<Vec<_>>();
        if proposal.is_empty() {
            let note = if pairs.len() == 1 { format!("No changes needed for map {}.", names[0]) } else { "No changes needed.".to_string() };
            return Ok((if left_out.is_empty() { note } else { format!("{note} {left_out}.") }, 0, None));
        }
        let cells = proposal.cells;
        let mut label = if names.len() == 1 {
            format!("Copy map {} {description} from {} · {cells} cells", names[0], panes[from].title)
        } else {
            format!("Copy {} maps {description} from {} · {cells} cells", names.len(), panes[from].title)
        };
        if skipped > 0 {
            label.push_str(&format!(" · {skipped} skipped"));
        }
        if mode != Mode::Absolute
            && let Some((cell, value)) = plan.planned.iter().flat_map(|item| &item.transfer.cells).find_map(|c| {
                let v = c.stored?;
                (v != c.recipient_current).then_some((c, v))
            })
        {
            label.push_str(&format!(
                " · 0x{:X} · Original {} · current {} → {value}",
                cell.offset, cell.recipient_original, cell.recipient_current
            ));
        }
        for warning in plan.planned.iter().flat_map(|item| &item.transfer.warnings) {
            label.push_str(&format!(" · {warning}"));
        }
        proposal.label.clone_from(&label);
        let target = &mut panes[to];
        let (note, cells, held) = match held::commit(to, target.grid, &target.title, proposal) {
            Outcome::Done => {
                target.grid.note = Some(label.clone());
                (format!("{}: {label}", target.title), cells, None)
            }
            Outcome::Held(held) => (held.note.clone(), 0, Some(held)),
            Outcome::Refused(why) => return Err(why),
        };
        Ok((if left_out.is_empty() { note } else { format!("{note}. {left_out}.") }, cells, held))
    }
}

/// A map to carry over and the map it goes to in the other file.
#[derive(Clone, Debug)]
pub struct MapPair {
    pub donor: MapDef,
    pub recipient: MapDef,
}
