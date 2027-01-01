//! Operator-built, bounded sequences for a selected set of maps. The complete
//! preimage and step definitions are part of the saved review. All operations
//! run in order against scratch bytes. Only the net changes reach the grid.
use super::*;
use le_core::{
    Image,
    edit::{Op, Patch},
};
use std::collections::BTreeSet;

const SEQUENCES: &str = "map-sequences.json";
const MAX_STEPS: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
enum Step {
    Fill(usize, f64),
    Add(usize, f64),
    Percent(usize, f64),
    State(Pattern),
    Require(usize, f64, f64),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sequence {
    name: String,
    start: Pattern,
    steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Book {
    schema_version: u32,
    sequences: Vec<Sequence>,
}
impl Book {
    fn read(p: &Project) -> Result<Self, String> {
        let data = match fsio::read_confined(p.root(), &p.root().join(SEQUENCES), LIMIT) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self { schema_version: 1, sequences: vec![] }),
            Err(e) => return Err(e.to_string()),
        };
        let book: Self = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
        if book.schema_version != 1
            || book.sequences.len() > 128
            || book.sequences.iter().any(|s| s.steps.is_empty() || s.steps.len() > MAX_STEPS)
        {
            return Err("Unsupported sequence library.".into());
        }
        Ok(book)
    }
    fn save(&mut self, p: &Project, s: &Sequence) -> Result<(), String> {
        if !p.is_writable() || Self::read(p)? != *self {
            return Err("Cannot save. Check the project and reopen the sequence library.".into());
        }
        let mut next = self.clone();
        if s.name.trim().is_empty()
            || s.name.len() > 80
            || self.sequences.len() >= 128
            || self.sequences.iter().any(|x| x.name.trim().eq_ignore_ascii_case(s.name.trim()))
        {
            return Err("Choose a unique name up to 80 bytes. The limit is 128 sequences.".into());
        }
        next.sequences.push(s.clone());
        let bytes = serde_json::to_vec_pretty(&next).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("Sequence library exceeds 2 MiB.".into());
        }
        fsio::atomic_write(&p.root().join(SEQUENCES), &bytes).map_err(|e| e.to_string())?;
        *self = next;
        Ok(())
    }
}

struct Simulation {
    stamp: DocumentStamp,
    proposal: Proposal,
    lines: Vec<String>,
}

fn key_for(packs: Packs<'_>, member: &Member) -> Result<MapIndex, String> {
    let (pi, (pack, _)) =
        packs.iter().enumerate().find(|(_, (pack, on))| *on && pack.pack_id == member.pack).ok_or("Pack disabled or removed.")?;
    let mi = pack.maps.iter().position(|m| m.map_id == member.map).ok_or("Map removed.")?;
    Ok((pi, mi))
}

impl Step {
    fn label(&self, names: &[String]) -> String {
        let name = |i: usize| names.get(i).map_or("Unknown map", String::as_str);
        match self {
            Self::Fill(i, v) => format!("Fill {} with {v}", name(*i)),
            Self::Add(i, v) => format!("Add {v} to {}", name(*i)),
            Self::Percent(i, v) => format!("Change {} by {v}%", name(*i)),
            Self::State(s) => format!("Set state {} · {} maps", s.name, s.members.len()),
            Self::Require(i, a, b) => format!("Require {} within {a} to {b}", name(*i)),
        }
    }

    fn simulate(
        &self,
        p: &Project,
        scratch: &HexGrid,
        registry: &Registry,
        maps: &[MapDef],
        start: &Pattern,
        library: &Library,
    ) -> Result<Option<Proposal>, String> {
        let map = |i: usize| maps.get(i).ok_or("Missing sequence target.");
        let (m, op) = match self {
            Self::Fill(i, v) if v.is_finite() => (map(*i)?, Op::Set(*v)),
            Self::Add(i, v) if v.is_finite() => (map(*i)?, Op::Add(*v)),
            Self::Percent(i, v) if v.is_finite() => (map(*i)?, Op::Percent(*v)),
            Self::Require(i, min, max) if min.is_finite() && max.is_finite() && min <= max => {
                let m = map(*i)?;
                for (r, c) in coords(m) {
                    let value = m.value_at(&scratch.image, r, c).ok_or("Missing or non-finite value.")?;
                    if value < *min || value > *max {
                        return Err(format!("{} row {}, column {} is {value}, outside {min} to {max}.", m.name, r + 1, c + 1));
                    }
                }
                return Ok(None);
            }
            Self::State(state) => {
                if !library.patterns.contains(state) || !contained(state, start) {
                    return Err("Named state changed or outside selection.".into());
                }
                let packs = p.pack_list().collect::<Vec<_>>();
                let keys = state.members.iter().map(|m| key_for(&packs, m)).collect::<Result<Vec<_>, _>>()?;
                return state.proposal(p, scratch, &keys, registry).map(Some);
            }
            _ => return Err("Invalid number or range.".into()),
        };
        m.propose(&scratch.image, coords(m), &op).map(Some)
    }
}

fn contained(state: &Pattern, all: &Pattern) -> bool {
    state.members.iter().all(|m| all.members.iter().any(|t| m.pack == t.pack && m.map == t.map && m.definition == t.definition))
}
fn coords(m: &MapDef) -> impl Iterator<Item = (usize, usize)> {
    (0..m.rows as usize).flat_map(move |r| (0..m.columns as usize).map(move |c| (r, c)))
}

impl Sequence {
    fn digest(&self) -> Result<String, String> {
        serde_json::to_vec(self).map(|bytes| fsio::sha256_hex(&bytes)).map_err(|e| e.to_string())
    }
    fn keys(&self, p: &Project) -> Result<Vec<MapIndex>, String> {
        let packs = p.pack_list().collect::<Vec<_>>();
        self.start.members.iter().map(|m| key_for(&packs, m)).collect()
    }
    fn simulate(&self, p: &Project, g: &HexGrid, registry: &Registry, keys: &[MapIndex]) -> Result<Simulation, String> {
        if self.steps.is_empty() || self.steps.len() > MAX_STEPS {
            return Err("Use 1 to 64 steps.".into());
        }
        if self.start != Pattern::capture(p, g, keys)? {
            return Err("Starting values or definitions differ. Review the starting maps again.".into());
        }
        let packs = p.pack_list().collect::<Vec<_>>();
        let maps = self
            .start
            .members
            .iter()
            .map(|member| {
                let m = map(&packs, key_for(&packs, member)?);
                m.validate(g.image.len())?;
                if m.evidence.as_ref().is_some_and(|e| e.conflict) {
                    return Err("Resolve conflicting definitions first.".to_owned());
                }
                Ok(m)
            })
            .collect::<Result<Vec<_>, String>>()?;
        let protected = Location::new(p, g.element_index).read(registry)?;
        let library = Library::read(p)?;
        let mut scratch = HexGrid::new(Image::new(g.image.data().to_vec()));
        scratch.element_index = g.element_index;
        let mut touched = BTreeSet::new();
        let mut lines = Vec::new();
        for (i, step) in self.steps.iter().enumerate() {
            let mut run = || -> Result<String, String> {
                let Some(proposal) = step.simulate(p, &scratch, registry, &maps, &self.start, &library)? else {
                    return Ok("Within bounds".into());
                };
                if proposal.clamped != 0 {
                    return Err("One or more cells would clip.".into());
                }
                g.check_restrictions(&proposal)?;
                for patch in &proposal.patches {
                    let range = patch.offset..patch.offset + patch.after.len();
                    if protection::hit(&protected, range.clone()) {
                        return Err(protection::REFUSAL.into());
                    }
                    if scratch.image.data().get(range.clone()) != Some(&patch.before[..])
                        || !scratch.image.write(patch.offset, &patch.after)
                    {
                        return Err("Conflicting byte changes.".into());
                    }
                    touched.extend(range);
                }
                Ok(proposal.summary())
            };
            lines.push(run().map_err(|e| format!("Step {} failed. {e}", i + 1))?);
        }
        let finish = Pattern::capture(p, &scratch, keys)?;
        let cells = self
            .start
            .members
            .iter()
            .zip(&finish.members)
            .map(|(a, b)| a.values.iter().zip(&b.values).filter(|(v, w)| v != w).count())
            .sum();
        let mut patches: Vec<Patch> = vec![];
        for offset in touched {
            let (before, after) = (g.image.data()[offset], scratch.image.data()[offset]);
            if before == after {
                continue;
            }
            if let Some(run) = patches.last_mut()
                && run.offset + run.after.len() == offset
            {
                run.before.push(before);
                run.after.push(after);
            } else {
                patches.push(Patch { offset, before: vec![before], after: vec![after] });
            }
        }
        let proposal =
            Proposal { label: format!("Edit sequence · {} steps", self.steps.len()), patches, cells, clamped: 0, merge_key: None };
        Ok(Simulation { stamp: DocumentStamp::capture(g, Some(p)), proposal, lines })
    }
}

pub(in crate::maps_ui::selection_tools) struct Editor {
    keys: Vec<MapIndex>,
    names: Vec<String>,
    states: Vec<Pattern>,
    book: Book,
    pinned: Option<String>,
    draft: Sequence,
    map: usize,
    value: f64,
    upper: f64,
    review: Option<Simulation>,
    error: Option<String>,
    note: String,
}
impl Editor {
    pub(in crate::maps_ui::selection_tools) fn new(keys: Vec<MapIndex>, p: &Project, g: &HexGrid) -> Result<Self, String> {
        let start = Pattern::capture(p, g, &keys)?;
        let packs = p.pack_list().collect::<Vec<_>>();
        let names = start
            .members
            .iter()
            .map(|m| {
                let (pi, mi) = key_for(&packs, m)?;
                let (pack, _) = packs[pi];
                let m = &pack.maps[mi];
                Ok(format!("{} · {} · {:X}h {}", pack.name, m.name, m.address, m.unit))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let states = Library::read(p)?.patterns.into_iter().filter(|s| contained(s, &start)).collect();
        Ok(Self {
            keys,
            names,
            states,
            book: Book::read(p)?,
            pinned: None,
            draft: Sequence { name: String::new(), start, steps: vec![] },
            map: 0,
            value: 0.,
            upper: 100.,
            review: None,
            error: None,
            note: String::new(),
        })
    }

    pub(in crate::maps_ui::selection_tools) fn options(p: &Project, g: &HexGrid) -> Result<Vec<crate::maps_ui::SavedSequence>, String> {
        let library = Library::read(p)?;
        Book::read(p)?
            .sequences
            .iter()
            .map(|s| {
                let check = || -> Result<(), String> {
                    if !p.is_writable() {
                        return Err("Read-only project.".into());
                    }
                    if s.start != Pattern::capture(p, g, &s.keys(p)?)? {
                        return Err("Starting values or definitions differ.".into());
                    }
                    if s.steps.iter().any(|step| matches!(step,Step::State(pattern) if !library.patterns.contains(pattern))) {
                        return Err("A required named state changed.".into());
                    }
                    Ok(())
                };
                Ok(crate::maps_ui::SavedSequence { name: s.name.clone(), digest: s.digest()?, unavailable: check().err() })
            })
            .collect()
    }

    pub(in crate::maps_ui::selection_tools) fn pinned(digest: &str, p: &Project, g: &HexGrid, registry: &Registry) -> Result<Self, String> {
        if !p.is_writable() {
            return Err("Read-only project.".into());
        }
        let saved = Book::read(p)?
            .sequences
            .into_iter()
            .find(|s| s.digest().as_deref() == Ok(digest))
            .ok_or("The pinned sequence changed or was removed. Pin it again.")?;
        let mut editor = Self::new(saved.keys(p)?, p, g)?;
        editor.draft = saved;
        editor.pinned = Some(digest.to_owned());
        editor.review = Some(editor.draft.simulate(p, g, registry, &editor.keys)?);
        Ok(editor)
    }

    fn verify(&self, p: &Project, g: &HexGrid, registry: &Registry) -> Result<Proposal, String> {
        if let Some(digest) = &self.pinned
            && (self.draft.digest()? != *digest || !Book::read(p)?.sequences.contains(&self.draft))
        {
            return Err("The pinned sequence changed. Reopen it before applying.".into());
        }
        let preview = self.review.as_ref().ok_or("Simulate the sequence first.")?;
        if !p.is_writable() || !preview.stamp.matches(g, Some(p)) {
            return Err("The target changed or is read-only. Review again.".into());
        }
        let current = self.draft.simulate(p, g, registry, &self.keys)?;
        if current.proposal != preview.proposal || current.lines != preview.lines {
            return Err("The sequence changed. Review again.".into());
        }
        Ok(current.proposal)
    }

    pub(in crate::maps_ui::selection_tools) fn show(
        &mut self,
        ctx: &egui::Context,
        open: &mut bool,
        p: &Project,
        g: &mut HexGrid,
        registry: &Registry,
    ) {
        dialog::window(ctx, "Edit sequences").open(open).default_width(640.).show(ctx, |ui| {
            if let Err(e) = self.body(ui, p, g, registry) {
                self.review = None;
                self.note.clear();
                self.error = Some(e);
            }
            if let Some(e) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            if !self.note.is_empty() {
                ui.label(&self.note);
            }
        });
    }

    fn body(&mut self, ui: &mut Ui, p: &Project, g: &mut HexGrid, registry: &Registry) -> Result<(), String> {
        ui.weak("Steps use whole selected maps in shown units. Saved sequences require the same definitions and starting fields. One undo restores the entire edit.");
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.menu_button("Saved for this selection", |ui| {
                let mut found = false;
                for s in &self.book.sequences {
                    if s.start.same_set(&self.draft.start) {
                        found = true;
                        if ui.button(&s.name).clicked() {
                            self.draft = s.clone();
                            changed = true;
                            ui.close();
                        }
                    }
                }
                if !found {
                    ui.weak("No saved sequences for these maps.");
                }
            });
            let l = ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut self.draft.name).desired_width(165.).char_limit(80)).labelled_by(l.id);
            if ui.button("New").clicked() {
                self.draft.steps.clear();
                self.draft.name.clear();
                changed = true;
            }
        });
        if changed && self.draft.steps.is_empty() {
            self.draft.start = Pattern::capture(p, g, &self.keys)?;
        }
        ui.separator();
        egui::ComboBox::from_label("Target map").selected_text(&self.names[self.map]).width(350.).show_ui(ui, |ui| {
            for (i, name) in self.names.iter().enumerate() {
                ui.selectable_value(&mut self.map, i, name);
            }
        });
        let mut add = None;
        ui.add_enabled_ui(self.draft.steps.len() < MAX_STEPS, |ui| {
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("Value / minimum");
                ui.add(egui::DragValue::new(&mut self.value).speed(0.1)).labelled_by(label.id);
                if ui.button("Fill").clicked() {
                    add = Some(Step::Fill(self.map, self.value))
                }
                if ui.button("Add").clicked() {
                    add = Some(Step::Add(self.map, self.value))
                }
                if ui.button("Change %").clicked() {
                    add = Some(Step::Percent(self.map, self.value))
                }
            });
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("Maximum");
                ui.add(egui::DragValue::new(&mut self.upper).speed(0.1)).labelled_by(label.id);
                if ui.button("Check range").clicked() {
                    add = Some(Step::Require(self.map, self.value, self.upper))
                }
                ui.menu_button("Set named state", |ui| {
                    if self.states.is_empty() {
                        ui.weak("Save a named state for these maps or a subset first.");
                    }
                    for state in &self.states {
                        let matched = state
                            .members
                            .iter()
                            .filter_map(|m| self.draft.start.members.iter().position(|v| v.pack == m.pack && v.map == m.map))
                            .filter_map(|i| self.names.get(i))
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ");
                        if ui.button(format!("{} · {matched}", state.name)).clicked() {
                            add = Some(Step::State(state.clone()));
                            ui.close();
                        }
                    }
                });
            });
        });
        if let Some(step) = add {
            self.draft.steps.push(step);
            changed = true;
        }
        ui.separator();
        let mut remove = None;
        let mut swap = None;
        egui::ScrollArea::vertical().max_height(200.).id_salt("steps").show(ui, |ui| {
            for (i, step) in self.draft.steps.iter().enumerate() {
                ui.push_id(i, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("Remove").clicked() {
                            remove = Some(i)
                        }
                        if i > 0 && ui.small_button("Up").clicked() {
                            swap = Some(i)
                        }
                        ui.label(format!("{}. {}", i + 1, step.label(&self.names)));
                        if let Some(line) = self.review.as_ref().and_then(|r| r.lines.get(i)) {
                            ui.weak(line);
                        }
                    })
                });
            }
        });
        if let Some(i) = remove {
            self.draft.steps.remove(i);
            changed = true;
        }
        if let Some(i) = swap {
            self.draft.steps.swap(i - 1, i);
            changed = true;
        }
        if changed {
            self.pinned = None;
            self.error = None;
            self.note.clear();
            self.review = None;
        }
        if ui.add_enabled(!self.draft.steps.is_empty(), egui::Button::new("Simulate all steps")).clicked() {
            self.error = None;
            self.note.clear();
            self.review = Some(self.draft.simulate(p, g, registry, &self.keys)?);
        }
        let Some(sim) = &self.review else { return Ok(()) };
        let count = sim.proposal.patches.len();
        ui.label(format!("{} · {count} changed runs", sim.proposal.summary()));
        egui::ScrollArea::vertical().id_salt("sequence-result").max_height(100.).show(ui, |ui| {
            for run in &sim.proposal.patches {
                for (i, (before, after)) in run.before.chunks(12).zip(run.after.chunks(12)).enumerate() {
                    ui.monospace(format!("{:08X}  {before:02X?} → {after:02X?}", run.offset + i * 12));
                }
            }
        });
        let (save, apply) = ui
            .horizontal(|ui| {
                (
                    ui.add_enabled(p.is_writable() && !self.draft.name.trim().is_empty(), egui::Button::new("Save sequence")).clicked(),
                    ui.add_enabled(p.is_writable() && count > 0, egui::Button::new("Apply reviewed sequence")).clicked(),
                )
            })
            .inner;
        if save {
            self.verify(p, g, registry)?;
            self.book.save(p, &self.draft)?;
            self.note = "Sequence saved in this project.".into();
        }
        if apply {
            let proposal = self.verify(p, g, registry)?;
            let rev = g.image.revision();
            g.commit(proposal);
            if g.image.revision() == rev {
                return Err(g.note.clone().unwrap_or_else(|| "Sequence not applied.".into()));
            }
            self.review = None;
            self.note = "Sequence applied. Undo restores the starting values.".into();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_final_condition_leaves_whole_sequence_untouched_and_replay_undoes_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::create(&dir.path().join("sequence.ltproj"), "Example", vec![0; 32]).unwrap();
        let mut pack = Pack::new("Maps", Origin::User);
        for (name, at) in [("a", 1), ("b", 4)] {
            let mut m = MapDef::new(name, &p.active_element().element_id, at, 1, 1, le_core::DataMode::U8);
            m.map_id = name.into();
            pack.maps.push(m);
        }
        p.save_pack(pack).unwrap();
        let mut grid = crate::app::session::project_grid(&p, 1.);
        let registry = Registry::default();
        let state = Pattern::capture(&p, &grid, &[(0, 1)]).unwrap().parse("On", &["1".into()]).unwrap();
        let mut lib = Library::read(&p).unwrap();
        lib.replace(&p, Library { schema_version: 1, patterns: vec![state.clone()] }).unwrap();
        let mut ed = Editor::new(vec![(0, 0), (0, 1)], &p, &grid).unwrap();
        ed.draft.name = "Test".into();
        ed.draft.steps = vec![Step::Fill(0, 7.), Step::Add(0, 1.), Step::State(state), Step::Require(0, 0., 7.)];
        let error = ed.draft.simulate(&p, &grid, &registry, &ed.keys).err().unwrap();
        assert!(error.contains("Step 4"), "{error}");
        assert_eq!(grid.image.data(), [0; 32]);
        assert!(!grid.changes.can_undo());
        ed.draft.steps[3] = Step::Require(0, 8., 8.);
        ed.review = Some(ed.draft.simulate(&p, &grid, &registry, &ed.keys).unwrap());
        ed.book.save(&p, &ed.draft).unwrap();
        ed.draft = Book::read(&p).unwrap().sequences.remove(0);
        let saved = Editor::options(&p, &grid).unwrap().remove(0);
        assert!(saved.unavailable.is_none());
        let pinned = Editor::pinned(&saved.digest, &p, &grid, &registry).unwrap();
        let proposal = ed.verify(&p, &grid, &registry).unwrap();
        assert_eq!(pinned.verify(&p, &grid, &registry).unwrap(), proposal);
        assert_eq!(grid.image.data(), [0; 32], "opening a pin only simulates");
        grid.commit(proposal);
        assert!(Editor::options(&p, &grid).unwrap()[0].unavailable.is_some());
        assert!(Editor::pinned(&saved.digest, &p, &grid, &registry).is_err());
        assert_eq!(&grid.image.data()[1..5], [8, 0, 0, 1]);
        assert!(ed.verify(&p, &grid, &registry).is_err());
        grid.undo();
        let fresh = Editor::pinned(&saved.digest, &p, &grid, &registry).unwrap();
        let mut book = Book::read(&p).unwrap();
        book.sequences[0].steps[0] = Step::Fill(0, 5.);
        fsio::atomic_write(&p.root().join(SEQUENCES), &serde_json::to_vec(&book).unwrap()).unwrap();
        assert!(fresh.verify(&p, &grid, &registry).is_err());
        assert!(Editor::pinned(&saved.digest, &p, &grid, &registry).is_err());
        assert_eq!(grid.image.data(), [0; 32]);
        assert!(!grid.changes.can_undo());
    }
}
