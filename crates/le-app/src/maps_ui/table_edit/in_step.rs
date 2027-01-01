//! A map window whose map belongs to a bank group that is kept in step. A
//! change to its cells is not written at once. It waits, together with the same
//! values for every other member, until the user has seen the list of maps
//! and applies it. The members then change in one undo step, or none does.
//!
//! Only cell edits made in a map window come this way. Whatever writes bytes
//! another way (the hex view, edits of several maps, saved edits, imports,
//! plugins) leaves the other members alone, and the group shows as differing.

use super::*;
use crate::maps_ui::selection_tools::{Kept, Tools};
use le_core::maps::batch::Preview;

/// Another member of the group, as its pack defines it now.
struct Other {
    /// The pack and the map, as the lists name a map.
    name: String,
    map: MapDef,
    /// A source pack is never written.
    source: bool,
    /// The breakpoints of other maps that lie in this member's cells.
    guard: AxisGuard,
}

impl Other {
    fn find(project: &Project, (pack_id, map_id): &(String, String), group: &str) -> Result<Self, String> {
        let missing = || format!("A member of {group} is missing or its pack is switched off. Review the group in Bank groups.");
        let (pack, _) = project.pack_list().find(|(pack, on)| *on && pack.pack_id == *pack_id).ok_or_else(missing)?;
        let map = pack.with_table(pack.maps.iter().find(|m| m.map_id == *map_id).ok_or_else(missing)?);
        Ok(Self { name: format!("{} · {}", pack.name, map.name), guard: AxisGuard::new(&map, project), source: pack.is_source(), map })
    }
}

/// The group that keeps a window's map in step.
struct Link {
    group: String,
    /// The window's map as its pack defines it, whatever scale the window shows.
    own: MapDef,
    /// The other members, or why none of them can follow.
    others: Result<Vec<Other>, String>,
}

impl Link {
    /// The edit with every other member's share of it, and the list to show
    /// first. `None` when no other member would change. An error names the
    /// member that cannot take the edit: then nothing at all is written.
    fn propose(&self, image: &le_core::Image, edit: &Proposal) -> Result<Option<(Proposal, Review)>, String> {
        let others = self.others.as_ref().map_err(|why| format!("Not applied: {why}"))?;
        let stop = |name: &str, why: String| {
            format!("Not applied: {name} cannot take this edit ({}). {} is kept in step.", why.trim_end_matches('.'), self.group)
        };
        let mut rows = vec![format!("This map · {} · 0x{:X} · {}", self.own.name, self.own.address, count(edit.cells))];
        let mut parts = vec![edit.clone()];
        for other in others {
            if other.source {
                return Err(stop(&other.name, "its pack is a read-only source pack".into()));
            }
            let followed = Preview::follow(&self.own, edit, &other.map, image).map_err(|e| stop(&other.name, e))?;
            let part = followed.preview.proposal(&other.map, image, |_| true).map_err(|e| stop(&other.name, e))?;
            other.guard.check(&part).map_err(|e| stop(&other.name, e))?;
            let differed = match followed.differed {
                0 => String::new(),
                n => format!(" · {n} differed before"),
            };
            rows.push(format!("{} · 0x{:X} · {}{differed}", other.name, other.map.address, count(part.cells)));
            parts.push(part);
        }
        let maps = parts.iter().filter(|part| !part.is_empty()).count();
        if maps < 2 {
            return Ok(None);
        }
        let label = format!("{} · {} · {maps} maps", edit.label, self.group);
        let proposal =
            le_core::edit::join(label, parts).map_err(|_| format!("Not applied: two members of {} write the same bytes.", self.group))?;
        Ok(Some((proposal, Review { group: self.group.clone(), action: edit.label.clone(), rows, maps, key: None })))
    }
}

fn count(cells: usize) -> String {
    match cells {
        0 => "no cell changes".into(),
        1 => "1 cell".into(),
        n => format!("{n} cells"),
    }
}

/// Worked out when the bank groups or the definitions change, not every frame.
#[derive(Default)]
pub(in crate::maps_ui) struct InStep {
    /// The bank groups' revision and the pack generation this was worked out for.
    key: Option<(u64, u64)>,
    link: Option<Link>,
}

impl InStep {
    pub(in crate::maps_ui) fn refresh(&mut self, tools: &Tools, project: &Project, pack: &Pack, map: &MapDef) {
        let key = Some((tools.groups_revision(), project.pack_generation()));
        if self.key == key {
            return;
        }
        self.key = key;
        let mut kept = tools.kept_in_step(&pack.pack_id, &map.map_id);
        self.link = match kept.len() {
            0 => None,
            1 => {
                let Kept { group, others } = kept.remove(0);
                let others = others.iter().map(|member| Other::find(project, member, &group)).collect();
                Some(Link { group, own: pack.with_table(map), others })
            }
            _ => {
                let names: Vec<_> = kept.iter().map(|k| k.group.as_str()).collect();
                let why = format!("This map is kept in step by {}. Untick all but one in Bank groups.", names.join(" and "));
                Some(Link { group: names.join(" and "), own: pack.with_table(map), others: Err(why) })
            }
        };
    }
}

/// What the user sees before an edit is written to a whole group.
pub(in crate::maps_ui) struct Review {
    group: String,
    /// What was done to the edited map, as its own undo step would be named.
    action: String,
    /// One line for each member, the edited map first.
    rows: Vec<String>,
    /// How many members change.
    maps: usize,
    /// The groups and definitions the rows were worked out from.
    key: Option<(u64, u64)>,
}

impl Review {
    /// Write the reviewed edit to every member as one undo step.
    pub(super) fn apply(self, win: &mut MapWindow, grid: &mut HexGrid, proposal: Proposal) {
        if self.key != win.in_step.key {
            win.note = Some(EXPIRED.into());
            return;
        }
        let revision = grid.image.revision();
        // The status line and the undo history name the group.
        grid.note = Some(proposal.summary());
        grid.changes.seal();
        grid.commit(proposal);
        win.entry_target = None;
        win.note = if grid.image.revision() == revision {
            // Refused, or waiting for a checksum review: the grid says which.
            grid.note.clone()
        } else {
            Some(format!("{} maps of {} changed together. One undo takes all of it back.", self.maps, self.group))
        };
    }
}

impl MapWindow {
    /// Hold an edit of a map that is kept in step until its group has been
    /// reviewed. `Some` gives back an edit that no other map has to follow.
    pub(in crate::maps_ui) fn keep_in_step(&mut self, grid: &HexGrid, edit: Proposal) -> Option<Proposal> {
        let Some(link) = &self.in_step.link else { return Some(edit) };
        if edit.is_empty() {
            return Some(edit);
        }
        match link.propose(&grid.image, &edit) {
            Ok(None) => Some(edit),
            Ok(Some((proposal, review))) => {
                self.note = None;
                self.pending = Some(HeldEdit {
                    document: DocumentStamp::capture(grid, None),
                    element: grid.element_index,
                    generation: self.edit_generation,
                    map_id: self.map_id.clone(),
                    selection: self.selection(),
                    op: None,
                    proposal,
                    group: Some(Review { key: self.in_step.key, ..review }),
                });
                None
            }
            Err(why) => {
                self.pending = None;
                self.note = Some(why);
                None
            }
        }
    }
}

/// Under the header of a map that is kept in step: which group, and how many maps.
pub(in crate::maps_ui) fn strip(ui: &mut Ui, win: &MapWindow) {
    let Some(link) = &win.in_step.link else { return };
    egui::Frame::new().fill(ui.visuals().faint_bg_color).inner_margin(egui::Margin::symmetric(10, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        match &link.others {
            Ok(others) => ui
                .weak(format!("Kept in step · {} · {} maps", link.group, others.len() + 1))
                .on_hover_text("A change to these cells is listed for every map of the group first, and then written to all of them."),
            Err(why) => ui.colored_label(ui.visuals().warn_fg_color, format!("Kept in step, but edits are refused. {why}")),
        };
    });
}

/// The list of every member, before an edit of one of them is written to all.
/// `None` when no such edit waits; else whether a button was used.
pub(in crate::maps_ui) fn review(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid) -> Option<bool> {
    let held = win.pending.as_ref()?;
    let review = held.group.as_ref()?;
    let (mut apply, mut leave) = (false, false);
    egui::Frame::new().fill(crate::theme::pal().checked).corner_radius(4.0).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
        ui.strong(format!("Keep in step · {} · {}", review.group, review.action));
        egui::ScrollArea::vertical().id_salt("in-step").max_height(92.).show(ui, |ui| {
            for row in &review.rows {
                ui.label(row);
            }
        });
        ui.horizontal_wrapped(|ui| {
            apply = ui.button(format!("Apply to {} maps", review.maps)).clicked();
            leave = ui.button("Leave it").clicked();
            ui.weak(format!("{} · one undo", count(held.proposal.cells)));
        });
    });
    if apply {
        accept_pending(map, win, grid);
    }
    if leave {
        win.pending = None;
        win.note = None;
    }
    Some(apply || leave)
}
