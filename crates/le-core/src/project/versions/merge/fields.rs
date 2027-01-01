//! Project known maps onto file-order bit masks. A whole cell or stored
//! breakpoint is atomic, including all bytes of a packed field. Definitions
//! sharing bits have to be resolved together, but adjacent bits stay separate.
use super::*;
use crate::{
    DataMode,
    maps::{AxisDir, AxisSource},
};

#[derive(Debug)]
enum Part {
    Cell(usize, usize),
    Axis(AxisDir, usize),
}

#[derive(Debug)]
struct Member {
    pack: usize,
    map: usize,
    part: Part,
    at: usize,
    storage: DataMode,
}

#[derive(Debug)]
pub(super) struct Field {
    pub(super) mask: Vec<u8>,
    members: Vec<Member>,
}

impl Field {
    pub(super) fn remainder(mask: u8) -> Self {
        Self { mask: vec![mask], members: Vec::new() }
    }
}

struct Group {
    start: usize,
    field: Field,
}

impl Group {
    fn end(&self) -> usize {
        self.start + self.field.mask.len()
    }

    fn overlaps(&self, other: &Self) -> bool {
        (self.start.max(other.start)..self.end().min(other.end()))
            .any(|i| self.field.mask[i - self.start] & other.field.mask[i - other.start] != 0)
    }

    fn include(&mut self, other: Self) {
        if self.start > other.start {
            let mut earlier = other;
            std::mem::swap(self, &mut earlier);
            self.include(earlier);
            return;
        }
        let end = self.end().max(other.end());
        self.field.mask.resize(end - self.start, 0);
        for (i, byte) in other.field.mask.into_iter().enumerate() {
            self.field.mask[other.start - self.start + i] |= byte;
        }
        self.field.members.extend(other.field.members);
    }

    fn finish(self, images: &Sources, ranges: &mut Vec<MergeRange>, element: usize, op: MergeOp) -> Result<(), Error> {
        let offsets = self.start..self.end();
        let differs = |a: &[u8], b: &[u8]| offsets.clone().zip(&self.field.mask).any(|(at, &mask)| (a[at] ^ b[at]) & mask != 0);
        let kind =
            MergeKind::classify_edits(differs(&images.base, &images.a), differs(&images.base, &images.b), !differs(&images.a, &images.b))
                .expect("only fields with a change are queued");
        check_limit(ranges.len())?;
        ranges.push(MergeRange { element, offsets, kind, choice: kind.automatic(op), field: Some(Box::new(self.field)) });
        Ok(())
    }
}

/// Group cumulative words before the overlap sweep. Two independently
/// changed deltas can move a downstream breakpoint on which both sources
/// agree. Resolve those axes as one decision, including all aliases.
pub(super) fn collect(
    project: &Project,
    element: usize,
    images: &Sources,
    ranges: &mut Vec<MergeRange>,
    op: MergeOp,
) -> Result<Vec<u8>, Error> {
    let mut covered = vec![0u8; images.base.len()];
    let mut pieces = Vec::new();
    let mut budget = crate::limits::MAX_PROJECT_JSON_BYTES as usize;
    let too_many = || Error::VersionRefused("Too many changed fields to review. Check alignment and the enabled packs.".into());
    let id = &project.manifest.elements[element].element_id;
    for (pack, (definition, _)) in project.pack_list().enumerate().filter(|(_, (_, on))| *on) {
        for (map, m) in definition.maps.iter().enumerate().filter(|(_, m)| &m.element_id == id) {
            let mut add =
                |at: usize, storage: DataMode, mask: u32, part: Part, pieces: &mut Vec<Group>, budget: &mut usize| -> Result<(), Error> {
                    let mut encoded = [0u8; 4];
                    let width = storage.width();
                    let bytes = &mut encoded[..width];
                    storage.encode(mask, bytes);
                    let Some(dest) = covered.get_mut(at..at.saturating_add(width)) else {
                        return Err(Error::VersionRefused(format!("{} exceeds its memory. Review the map before merging.", m.name)));
                    };
                    if !bytes.iter().enumerate().any(|(i, &bits)| {
                        let original = images.base[at + i];
                        ((images.a[at + i] ^ original) | (images.b[at + i] ^ original)) & bits != 0
                    }) {
                        return Ok(());
                    }
                    *budget = budget.checked_sub(std::mem::size_of::<Member>() + width).ok_or_else(too_many)?;
                    for (d, &byte) in dest.iter_mut().zip(bytes.iter()) {
                        *d |= byte;
                    }
                    let word = Member { pack, map, part, at, storage };
                    pieces.push(Group { start: at, field: Field { mask: bytes.to_vec(), members: vec![word] } });
                    Ok(())
                };
            let mask = m.bits.map_or(u32::MAX, |bits| bits.mask());
            for r in 0..m.rows as usize {
                for c in 0..m.columns as usize {
                    add(m.cell_offset(r, c), m.storage, mask, Part::Cell(r, c), &mut pieces, &mut budget)?;
                }
            }
            for dir in [AxisDir::X, AxisDir::Y] {
                let (AxisSource::Memory { storage, .. } | AxisSource::EmbeddedInRow { storage, .. }) = &m.axis(dir).source else {
                    continue;
                };
                let first = pieces.len();
                for i in 0..m.axis_len(dir) {
                    let at = m
                        .axis_offset(dir, i)
                        .ok_or_else(|| Error::VersionRefused(format!("Invalid {} axis in {}.", dir.label(), m.name)))?;
                    add(at, *storage, u32::MAX, Part::Axis(dir, i), &mut pieces, &mut budget)?;
                }
                if m.axis(dir).cumulative() && pieces.len() > first {
                    // Include unchanged encoded words in the display: their decoded
                    // value may also move. Padding and interleaved data remain independent.
                    let mut members = Vec::with_capacity(m.axis_len(dir));
                    for i in 0..m.axis_len(dir) {
                        let at = m.axis_offset(dir, i).expect("checked above");
                        members.push(Member { pack, map, part: Part::Axis(dir, i), at, storage: *storage });
                    }
                    let start = members.iter().map(|m| m.at).min().unwrap();
                    let end = members.iter().map(|m| m.at).max().unwrap() + storage.width();
                    budget = budget.checked_sub(end - start + members.len() * std::mem::size_of::<Member>()).ok_or_else(too_many)?;
                    let mut mask = vec![0; end - start];
                    for m in &members {
                        mask[m.at - start..m.at - start + storage.width()].fill(0xff);
                    }
                    pieces.truncate(first);
                    pieces.push(Group { start, field: Field { mask, members } });
                }
            }
        }
    }
    pieces.sort_by_key(|g| g.start);
    let mut active: Vec<Group> = Vec::new();
    for mut next in pieces {
        let start = next.start;
        let mut i = 0;
        while i < active.len() {
            if active[i].end() <= start {
                active.swap_remove(i).finish(images, ranges, element, op)?;
            } else if active[i].overlaps(&next) {
                next.include(active.swap_remove(i));
            } else {
                i += 1;
            }
        }
        active.push(next);
    }
    for g in active {
        g.finish(images, ranges, element, op)?;
    }
    Ok(covered)
}

impl VersionMerge {
    /// Display each definition sharing the range, with decoded source and
    /// proposed values. A collapsed alias still participates in the decision.
    pub fn field_values<'a>(&'a self, project: &'a Project, index: usize) -> impl Iterator<Item = [String; 5]> + 'a {
        let row = self.ranges.get(index).filter(|_| self.is_current(project));
        row.into_iter().flat_map(move |row| {
            let src = &self.sources[row.element];
            row.field.iter().flat_map(|f| &f.members).filter_map(move |member| {
                let map = project.pack_data.get(member.pack)?.maps.get(member.map)?;
                let label = match member.part {
                    Part::Cell(r, c) => format!("{} · R{} C{} · {}", map.name, r + 1, c + 1, map.unit),
                    Part::Axis(dir, i) => {
                        let kind = if map.axis(dir).cumulative() { "cumulative axis" } else { "axis" };
                        format!("{} · {} {kind} {} · {}", map.name, dir.label(), i + 1, map.axis(dir).unit)
                    }
                };
                let value = |bytes: &[u8]| {
                    let Some(raw) = crate::decode(bytes, member.at, member.storage) else { return "Unavailable".to_string() };
                    let number = match member.part {
                        Part::Cell(..) => map.value_of(map.field(raw)),
                        Part::Axis(dir, i) if map.axis(dir).cumulative() => map.axis_values_in(dir, bytes)[i],
                        Part::Axis(dir, _) => map.axis(dir).shown(raw),
                    };
                    if number.is_finite() { number.to_string() } else { "Undefined".into() }
                };
                let result = if row.choice.is_some() { value(&self.output[row.element]) } else { "Choose source".into() };
                Some([label.trim_end_matches([' ', '·']).to_string(), value(&src.base), value(&src.a), value(&src.b), result])
            })
        })
    }
}

#[derive(Debug)]
pub struct MergeScope {
    pub name: String,
    pub related: Vec<String>,
    rows: Vec<usize>,
}

impl MergeScope {
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

impl VersionMerge {
    pub fn has_map(&self, index: usize) -> bool {
        self.ranges.get(index).and_then(|r| r.field.as_ref()).is_some_and(|f| !f.members.is_empty())
    }

    /// Include only known fields of the chosen map. An overlapping decision
    /// still acts on all its aliases, which the UI lists before applying.
    pub fn map_scope(&self, project: &Project, index: usize) -> Option<MergeScope> {
        if !self.is_current(project) {
            return None;
        }
        let main = self.ranges.get(index)?.field.as_ref()?.members.first()?;
        let key = (main.pack, main.map);
        let mut related = BTreeSet::new();
        let mut rows = Vec::new();
        for (i, row) in self.ranges.iter().enumerate() {
            let Some(field) = &row.field else { continue };
            if !field.members.iter().any(|m| (m.pack, m.map) == key) {
                continue;
            }
            rows.push(i);
            related.extend(field.members.iter().map(|m| (m.pack, m.map)).filter(|k| *k != key));
        }
        let name = |(p, m): (usize, usize)| format!("{} / {}", project.pack_data[p].name, project.pack_data[p].maps[m].name);
        Some(MergeScope { name: name(key), related: related.into_iter().map(name).collect(), rows })
    }

    pub fn resolve_map(&mut self, project: &Project, index: usize, choice: MergeChoice) -> Result<(), Error> {
        let scope =
            self.map_scope(project, index).ok_or_else(|| Error::VersionRefused("Choose a known map in a current preview.".into()))?;
        for row in scope.rows {
            self.resolve(row, choice)?;
        }
        Ok(())
    }

    /// Count included and excluded decisions by stable identity. The saved
    /// operation plus its sparse exceptions reconstructs the exact choices.
    pub(super) fn map_decisions(&self, project: &Project) -> Vec<serde_json::Value> {
        let mut counts = BTreeMap::<(usize, usize), [usize; 3]>::new();
        for row in &self.ranges {
            let Some(field) = &row.field else { continue };
            let index = match row.choice.expect("resolved") {
                MergeChoice::Base => 0,
                MergeChoice::A => 1,
                MergeChoice::B => 2,
            };
            let mut seen = BTreeSet::new();
            for m in &field.members {
                let key = (m.pack, m.map);
                if seen.insert(key) {
                    counts.entry(key).or_default()[index] += 1;
                }
            }
        }
        counts
            .into_iter()
            .map(|((p, m), [base, a, b])| {
                let pack = &project.pack_data[p];
                let map = &pack.maps[m];
                serde_json::json!({"packId":pack.pack_id,"mapId":map.map_id,"name":map.name,"base":base,"a":a,"b":b})
            })
            .collect()
    }
}
