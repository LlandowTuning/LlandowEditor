//! The maps view of a comparison and the two-sided map window
//! (SPEC3 CMP-4).
//!
//! One row per map of side A's enabled packs: whether A changed it against A's
//! reference, where it is in B and how it was found, whether B still holds
//! A's reference values (the donor's change applies cleanly), whether B
//! already holds A's values, and the largest difference. Definitions unique
//! to B are listed separately and can never enter a donor selection.
//!
//! The rows are worked out off the UI thread, in chunks, with a progress note,
//! and again whenever the offset, a reference or a side's bytes change. The
//! old rows stay on screen until the new ones are ready.
//!
//! Double-clicking a row opens the map on both sides in one window: table, 2D
//! or 3D, side by side or one above the other, each cell coloured higher or
//! lower against the other side. "Use A's values" and "Use B's values" hand an
//! edit to the caller, who applies it through the receiving side's undoable
//! edits; a read-only side refuses them.
//!
//! The compare workspace opens this with [`CompareMaps::open`] and calls
//! [`CompareMaps::show`] each frame. Ticked rows go to Import changes through
//! [`Effect::Import`] and [`CompareMaps::ticked`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use egui_extras::{Column as Width, TableBuilder};
use le_core::Image;
use le_core::compare::{self, Alignment, BPlace, Direction, How, MapMatch, MapRow, RowFilter};
use le_core::edit::Proposal;
use le_core::maps::{Along, AxisDir, MapDef};
use le_core::project::Project;
use le_core::transfer;
use le_core::view::Show;
use le_ui::dialog;

use crate::app::background::Background;
use crate::maps_ui::views::Overlay;

/// Maps per chunk of the background work: progress is reported between chunks.
const CHUNK: usize = 250;

/// Which side of a comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Which {
    A,
    B,
}

impl Which {
    fn index(self) -> usize {
        match self {
            Which::A => 0,
            Which::B => 1,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Which::A => "A",
            Which::B => "B",
        }
    }
}

/// One side, as the maps view needs it.
#[derive(Clone)]
pub struct SideInput {
    /// "project · version", for the headings.
    pub title: String,
    /// The maps of the side's enabled packs (its active element).
    pub maps: Arc<Vec<MapDef>>,
    /// Pack owning each map at the corresponding index. IDs are unique only within a pack.
    pub pack_ids: Arc<Vec<String>>,
    /// Human-readable names for otherwise identical choices in the recipient picker.
    pub pack_names: Arc<HashMap<String, String>>,
    /// The memory shown on this side, even when it has no map definitions.
    pub element_id: String,
    /// The side's current bytes.
    pub bytes: Arc<Vec<u8>>,
    /// What the side is compared against; `None` for no reference.
    pub reference: Option<Arc<Vec<u8>>>,
    /// A short name for the reference, e.g. "Original".
    pub reference_name: String,
    /// The reference is the other side's bytes, not a version of this side.
    pub reference_is_other_side: bool,
    /// Edits to this side are refused.
    pub read_only: bool,
}

impl SideInput {
    fn pack_id(&self, index: usize) -> Option<&str> {
        self.pack_ids.get(index).map(String::as_str).filter(|id| !id.is_empty())
    }

    fn key(&self, index: usize) -> MapKey {
        let map = &self.maps[index];
        match self.pack_id(index) {
            Some(pack) if !map.map_id.is_empty() => MapKey::Packed(pack.to_owned(), map.map_id.clone()),
            _ => MapKey::Unscoped(index),
        }
    }

    fn recipient(&self, place: Option<BPlace>) -> Option<MapKey> {
        let place = place?;
        Some(match place.map {
            Some(index) => self.key(index),
            None => MapKey::Inferred(place.address),
        })
    }

    /// Only qualify names that would otherwise appear twice at the same
    /// address. Pack names and units can themselves repeat in copied packs.
    fn choice_details(&self) -> HashMap<usize, String> {
        let mut groups = HashMap::<_, Vec<usize>>::new();
        for (i, m) in self.maps.iter().enumerate() {
            groups.entry((m.address, &m.name)).or_default().push(i);
        }
        let mut details = HashMap::new();
        for group in groups.into_values().filter(|g| g.len() > 1) {
            let mut labels = HashMap::<_, Vec<usize>>::new();
            for i in group {
                let pack = self.pack_id(i).map_or("Definition", |id| {
                    self.pack_names.get(id).map(String::as_str).filter(|name| !name.trim().is_empty()).unwrap_or(id)
                });
                labels.entry((pack, self.maps[i].unit.trim())).or_default().push(i);
            }
            for ((pack, unit), indices) in labels {
                for (n, &i) in indices.iter().enumerate() {
                    let mut detail = format!(" · {pack}");
                    if indices.len() > 1 {
                        detail.push_str(&format!(" #{}", n + 1));
                    }
                    if !unit.is_empty() {
                        detail.push_str(&format!(" · {unit}"));
                    }
                    details.insert(i, detail);
                }
            }
        }
        details
    }

    /// The bytes to find maps in: the side's own reference (its Original,
    /// usually) when it has one, so changes already made do not hide a map.
    fn match_bytes(&self) -> &[u8] {
        match &self.reference {
            Some(r) if !self.reference_is_other_side && r.len() == self.bytes.len() => r,
            _ => &self.bytes,
        }
    }
}

#[cfg(test)]
impl SideInput {
    /// A writable side with no reference.
    pub fn new(title: impl Into<String>, maps: Vec<MapDef>, bytes: Vec<u8>) -> Self {
        SideInput {
            title: title.into(),
            pack_ids: Arc::default(),
            pack_names: Arc::default(),
            element_id: maps.first().map(|m| m.element_id.clone()).unwrap_or_default(),
            maps: Arc::new(maps),
            bytes: Arc::new(bytes),
            reference: None,
            reference_name: "none".into(),
            reference_is_other_side: false,
            read_only: false,
        }
    }

    pub fn with_reference(mut self, name: impl Into<String>, bytes: Vec<u8>) -> Self {
        self.reference = Some(Arc::new(bytes));
        self.reference_name = name.into();
        self
    }

    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }
}

/// The two sides of a comparison.
#[derive(Clone)]
pub struct Sides {
    pub a: SideInput,
    pub b: SideInput,
}

impl Sides {
    fn get(&self, which: Which) -> &SideInput {
        match which {
            Which::A => &self.a,
            Which::B => &self.b,
        }
    }

    fn get_mut(&mut self, which: Which) -> &mut SideInput {
        match which {
            Which::A => &mut self.a,
            Which::B => &mut self.b,
        }
    }
}

/// The maps of a project's enabled packs, on its active element.
#[cfg(test)]
pub fn enabled_maps(project: &Project) -> Vec<MapDef> {
    enabled_maps_for(project, project.active_index())
}

/// A linked window can display a different element of the same project.
pub fn enabled_maps_for(project: &Project, index: usize) -> Vec<MapDef> {
    enabled_definitions(project, index).map(|(map, _)| map).collect()
}

pub(super) fn enabled_maps_and_packs_for(project: &Project, index: usize) -> (Vec<MapDef>, Vec<String>) {
    enabled_definitions(project, index).map(|(map, pack)| (map, pack.to_owned())).unzip()
}

fn enabled_definitions(project: &Project, index: usize) -> impl Iterator<Item = (MapDef, &str)> {
    let element = project.manifest().elements.get(index);
    project.pack_list().filter(|(_, on)| *on).flat_map(move |(p, _)| {
        p.maps
            .iter()
            .filter(move |m| element.is_some_and(|e| m.element_id == e.element_id))
            .map(move |m| (p.with_table(m), p.pack_id.as_str()))
    })
}

/// Only a fully qualified identity can outlive the current set of definitions.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum MapKey {
    Packed(String, String),
    Unscoped(usize),
    Inferred(u64),
}

/// One row of the maps view.
#[derive(Clone, Debug)]
pub struct Row {
    /// The core's row; for a picked ambiguous match, worked out at the place picked.
    pub row: MapRow,
    /// How the map was matched, with the alternatives.
    pub matched: MapMatch,
    /// The user picked one of the places of an ambiguous match.
    pub picked: bool,
    key: MapKey,
}

impl Row {
    /// Unmatched maps and ambiguous legacy IDs can use any defined map in B.
    /// Other ambiguous matches stay restricted to their verified candidates.
    fn manual(&self) -> bool {
        self.row.how == How::NotFound || (self.row.how == How::Ambiguous && self.matched.alternatives.is_empty())
    }

    /// One place in B was settled on, by the matching or by the user.
    pub fn found(&self) -> bool {
        self.row.how.is_found() || self.picked
    }

    /// The values can be compared and copied cell for cell.
    pub fn comparable(&self) -> bool {
        self.found() && self.matched.same_structure && self.row.b.is_some() && self.row.unit_issue.is_none()
    }
}

/// The filters of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Filter {
    /// The default for the donor job.
    #[default]
    ChangedInA,
    DifferentBetweenSides,
    DifferentBytes,
    NotFoundInB,
    OnlyInB,
    Ambiguous,
    Incompatible,
    All,
}

impl Filter {
    pub fn keeps(self, row: &Row) -> bool {
        match self {
            Filter::ChangedInA => RowFilter::ChangedInA.keeps(&row.row),
            Filter::DifferentBetweenSides => RowFilter::DifferentBetweenSides.keeps(&row.row),
            Filter::DifferentBytes => RowFilter::DifferentBytes.keeps(&row.row),
            Filter::NotFoundInB => RowFilter::NotFoundInB.keeps(&row.row),
            Filter::OnlyInB => false,
            Filter::Ambiguous => RowFilter::Ambiguous.keeps(&row.row),
            Filter::Incompatible => {
                row.row.unit_issue.is_some()
                    || row.row.how == How::StructureDiffers
                    || (row.found() && !row.matched.same_structure && row.row.b_equals_a.is_none())
            }
            Filter::All => true,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Filter::ChangedInA => "Changed in A",
            Filter::DifferentBetweenSides => "Different between sides",
            Filter::DifferentBytes => "Different bytes",
            Filter::NotFoundInB => "A only",
            Filter::OnlyInB => "B only",
            Filter::Ambiguous => "Ambiguous",
            Filter::Incompatible => "Incompatible",
            Filter::All => "All maps",
        }
    }
}

/// Only donor indices can address rows or be ticked for transfer. B-only
/// indices address the recipient's definitions directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReportIndex {
    Donor(usize),
    OnlyB(usize),
}

impl ReportIndex {
    fn row(self, rows: &[Row]) -> Option<&Row> {
        match self {
            Self::Donor(i) => rows.get(i),
            Self::OnlyB(_) => None,
        }
    }
    fn map<'a>(self, rows: &[Row], sides: &'a Sides) -> Option<&'a MapDef> {
        match self {
            Self::Donor(i) => sides.a.maps.get(rows.get(i)?.row.a),
            Self::OnlyB(i) => sides.b.maps.get(i),
        }
    }
}

/// The columns of the list, for sorting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Column {
    Map,
    ChangedInA,
    FoundInB,
    BVsARef,
    BVsA,
    Bytes,
    Delta,
}

impl Column {
    const ALL: [Column; 7] =
        [Column::Map, Column::ChangedInA, Column::FoundInB, Column::BVsARef, Column::BVsA, Column::Bytes, Column::Delta];

    fn label(self) -> &'static str {
        match self {
            Column::Map => "Map",
            Column::ChangedInA => "Changed in A",
            Column::FoundInB => "Found in B",
            Column::BVsARef => "B vs A-ref",
            Column::BVsA => "Values",
            Column::Bytes => "Bytes",
            Column::Delta => "Max Δ",
        }
    }

    fn tip(self) -> &'static str {
        match self {
            Column::Map => "Map name, symbol and folder",
            Column::ChangedInA => "Cells and axes of A that differ from A's reference",
            Column::FoundInB => "Where the map is in B, and how it was found",
            Column::BVsARef => "Whether B's cells and axes match A's reference",
            Column::BVsA => "Compare decoded values and breakpoints in B's units",
            Column::Bytes => "Compare whole cell words and stored breakpoints, excluding padding",
            Column::Delta => "Largest cell difference in B's units, and percent where meaningful",
        }
    }
}

/// An edit for one side, to apply through that side's undoable edits.
#[derive(Clone, Debug)]
pub struct Write {
    pub to: Which,
    /// The map as it lies in the receiving side.
    pub map: MapDef,
    /// An inferred destination has no definition in the receiving project.
    pub defined: bool,
    target_pack: Option<String>,
    donor: Box<MapDef>,
    planned: Proposal,
}

impl Write {
    /// Absolute value copy uses the same guards as Import Changes. No
    /// interpolation, unit conversions, clamping or partial writes here.
    fn prepare(
        to: Which,
        donor: &MapDef,
        map: &MapDef,
        defined: bool,
        source: &Image,
        target: &Image,
        recipient_maps: &[MapDef],
    ) -> Result<Self, String> {
        let mut options = transfer::Options::new(transfer::Mode::Absolute);
        options.all_cells = true;
        let item = transfer::PlanItem { donor, recipient: Some(map), options };
        let sides = transfer::Sides { donor_original: source, donor_edited: source, recipient_original: target, recipient_current: target };
        let plan = transfer::plan(&[item], &sides, recipient_maps);
        if let Some(skip) = plan.skipped.first() {
            return Err(skip.reason.to_string());
        }
        let mut planned = plan.proposal;
        if planned.clamped > 0 {
            return Err("Some values would be clipped. Review them in Import changes.".into());
        }
        if planned.is_empty() {
            return Err("No values would change.".into());
        }
        let from = if to == Which::B { "A" } else { "B" };
        planned.label = format!("Use {from}'s values: {}", donor.name);
        Ok(Self { to, map: map.clone(), defined, target_pack: None, donor: Box::new(donor.clone()), planned })
    }

    pub(super) fn touches(&self, source: &[std::ops::Range<usize>], target: &[std::ops::Range<usize>]) -> bool {
        let covered = |map: &MapDef, exclusions: &[std::ops::Range<usize>]| {
            !exclusions.is_empty() && cells_of(map).any(|at| exclusions.iter().any(|r| at < r.end && r.start < at + map.width()))
        };
        covered(&self.donor, source) || covered(&self.map, target)
    }

    /// A linked window may have changed definitions since this button was drawn.
    pub(super) fn matches(&self, project: &Project) -> bool {
        if !self.defined {
            return true;
        }
        let mut targets = project
            .pack_list()
            .filter(|(pack, on)| *on && self.target_pack.as_ref().is_none_or(|id| id == &pack.pack_id))
            .filter_map(|(pack, _)| pack.map(&self.map.map_id).filter(|m| m.element_id == self.map.element_id).map(|m| pack.with_table(m)));
        targets.next().as_ref() == Some(&self.map) && targets.next().is_none()
    }

    /// The edit against the receiving side's image as it is now: one
    /// [`Proposal`], so one undo step.
    pub fn proposal(&self, image: &Image) -> Result<Proposal, String> {
        if self.planned.patches.iter().any(|p| image.data().get(p.offset..p.offset + p.before.len()) != Some(p.before.as_slice())) {
            return Err("The destination changed. Review the comparison again.".into());
        }
        Ok(self.planned.clone())
    }
}

/// A ticked row, for Import changes.
#[derive(Clone, Debug)]
pub struct TickedMap {
    /// Index into side A's maps.
    pub a: usize,
    pub a_map: MapDef,
    pub how: How,
    /// B's own map, or the moved layout when B has no definition.
    pub b_map: Option<MapDef>,
    pub same_structure: bool,
}

/// What the caller must do after a frame.
#[derive(Clone, Debug)]
pub enum Effect {
    /// Apply this edit through the receiving side's undoable edits, then pass
    /// that side's new bytes back with [`CompareMaps::set_bytes`].
    Write(Box<Write>),
    /// "Send to Import changes" with these maps.
    Import(Vec<TickedMap>, u64),
    /// The user changed the offset here.
    Alignment(Alignment),
}

/// The background work in flight.
struct Job {
    generation: u64,
    rx: Background<Result<Done, String>>,
    progress: Arc<AtomicUsize>,
    total: usize,
    cancel: Arc<AtomicBool>,
}

struct Done {
    generation: u64,
    rows: Vec<Row>,
    ms: f64,
}

/// How a map window shows the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairView {
    Table,
    Curve,
    Surface,
}

/// What a map window's figures were worked out from. The row, and the pairing
/// behind it, can only change with `rows`; either side's bytes, definitions,
/// titles and permissions only with `inputs`.
#[derive(PartialEq)]
struct WorkedFrom {
    rows: u64,
    inputs: u64,
    scales: [String; 2],
    higher: Color32,
    lower: Color32,
}

/// The other side's lines over one side's plot.
struct OverlayData {
    values: Vec<Option<f64>>,
    xs: Vec<f64>,
    ys: Vec<f64>,
}

/// One side of a map window.
#[derive(Default)]
struct PaneData {
    /// The column and row breakpoints of the table.
    axes: [Vec<f64>; 2],
    /// Only where the map was found, and the two can be drawn on one plot.
    overlay: Option<OverlayData>,
}

/// Everything a map window shows that does not depend on the pointer or on how
/// it is laid out, kept from frame to frame.
struct Worked {
    from: WorkedFrom,
    /// The row, with its figures redone in the chosen scales.
    r: Row,
    native_a: MapDef,
    native_b: Option<MapDef>,
    /// The two definitions in the chosen scales.
    am: MapDef,
    b_def: Option<MapDef>,
    using_scale: bool,
    native_review: bool,
    comparable: bool,
    units: Option<transfer::UnitReview>,
    va: Vec<Option<f64>>,
    va_ref: Option<Vec<Option<f64>>>,
    vb: Option<Vec<Option<f64>>>,
    vb_ref: Option<Vec<Option<f64>>>,
    /// A's values in B's units.
    a_in_b: Option<Vec<Option<f64>>>,
    fills_a: Vec<Color32>,
    fills_b: Vec<Color32>,
    a_ro: bool,
    b_ro: bool,
    title: String,
    a_title: String,
    b_title: String,
    place: String,
    panes: [PaneData; 2],
}

/// Each plot stays in its native engineering units. Shade and report the same
/// signed A-to-B differences used in the list, in B's units.
fn converted(values: &[Option<f64>], review: &transfer::UnitReview) -> Vec<Option<f64>> {
    values.iter().map(|v| v.map(|x| review.convert_value(x)).filter(|x| x.is_finite())).collect()
}

/// `map`'s side of the window, with `other` to be drawn over it.
fn pane_data(map: &MapDef, img: &Image, other: Option<&MapDef>, other_img: &Image) -> PaneData {
    // Physical overlays keep the other map's native grid. The stricter
    // cell-by-cell comparison still gates all writes.
    let overlay = other.and_then(|o| {
        let review = transfer::unit_review(o, map).ok()?;
        if review.discrete() || !review.unknown.is_empty() {
            return None;
        }
        let axis = |dir| o.axis_values(dir, other_img).into_iter().map(|v| review.convert_axis(dir, v)).collect();
        Some(OverlayData {
            values: converted(&compare::map_values(o, other_img.data(), 0), &review),
            xs: axis(AxisDir::X),
            ys: axis(AxisDir::Y),
        })
    });
    PaneData { axes: [map.axis_values(AxisDir::X, img), map.axis_values(AxisDir::Y, img)], overlay }
}

/// One two-sided map window.
pub struct PairWindow {
    key: MapKey,
    recipient: Option<MapKey>,
    pub view: PairView,
    scales: [String; 2],
    /// One above the other, rather than side by side.
    pub stacked: bool,
    along: Along,
    cursor: (usize, usize),
    dragging: [Option<(usize, usize)>; 2],
    yaw: f32,
    pitch: f32,
    physical: bool,
    open: bool,
    /// What the last button did, or why it was refused.
    pub note: Option<String>,
    /// The text shown for the cell under the pointer.
    pub hover: Option<String>,
    worked: Option<Arc<Worked>>,
}

impl PairWindow {
    fn bind_recipient(&mut self, recipient: Option<MapKey>) {
        if self.recipient != recipient {
            self.recipient = recipient;
            self.scales[1].clear();
            self.hover = None;
            self.note = None;
        }
    }
}

/// The maps view of a comparison.
pub struct CompareMaps {
    pub open: bool,
    sides: Sides,
    alignment: Alignment,
    generation: u64,
    job: Option<Job>,
    rows: Vec<Row>,
    /// Bumped when the rows change, for the list's cache.
    rows_version: u64,
    /// How long the last full computation took.
    pub computed_ms: Option<f64>,
    /// Changes when a selection or a new match can invalidate a pending transfer.
    pub(super) pairing_revision: u64,
    choices: HashMap<MapKey, BPlace>,
    ticks: HashSet<MapKey>,
    pub filter: Filter,
    pub search: String,
    pub sort: Column,
    pub descending: bool,
    only_b: Vec<usize>,
    b_details: HashMap<usize, String>,
    /// The filtered and sorted rows, shared with the list while it draws them.
    shown: Arc<Vec<ReportIndex>>,
    /// Where the rows the list last drew are held (tests).
    #[cfg(test)]
    drawn: usize,
    /// The next computation starts only when this is signalled (tests).
    #[cfg(test)]
    hold: Option<std::sync::mpsc::Receiver<()>>,
    shown_key: Option<(u64, Filter, String, Column, bool)>,
    offset_text: String,
    offset_problem: Option<String>,
    services: Option<le_services::Services>,
    regional: bool,
    matching: bool,
    approved: Option<Arc<Vec<MapMatch>>>,
    /// The last note for the user, e.g. after "Send to Import changes".
    pub note: Option<String>,
    pub windows: Vec<PairWindow>,
    /// Both sides as images (current against reference), for the map windows.
    images: Option<(u64, Arc<Image>, Arc<Image>)>,
    inputs_version: u64,
    /// The higher and lower colours.
    pub higher: Color32,
    pub lower: Color32,
    ctx: Option<egui::Context>,
    effects: Vec<Effect>,
}

impl Drop for CompareMaps {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Release);
        }
    }
}

impl CompareMaps {
    /// Open the maps view of a comparison; the rows are worked out in the background.
    pub fn open(sides: Sides, alignment: Alignment) -> CompareMaps {
        let filter = if sides.a.maps.is_empty() || sides.a.reference.is_none() { Filter::All } else { Filter::default() };
        let mut cm = CompareMaps {
            open: true,
            b_details: sides.b.choice_details(),
            sides,
            alignment,
            generation: 0,
            job: None,
            rows: Vec::new(),
            rows_version: 0,
            computed_ms: None,
            pairing_revision: 0,
            choices: HashMap::new(),
            ticks: HashSet::new(),
            filter,
            search: String::new(),
            sort: Column::Map,
            descending: false,
            shown: Arc::default(),
            #[cfg(test)]
            drawn: 0,
            #[cfg(test)]
            hold: None,
            only_b: Vec::new(),
            shown_key: None,
            offset_text: offset_text(alignment.offset),
            offset_problem: None,
            services: None,
            regional: false,
            matching: false,
            approved: None,
            note: None,
            windows: Vec::new(),
            images: None,
            inputs_version: 0,
            higher: Color32::from_rgb(222, 74, 60),
            lower: Color32::from_rgb(60, 128, 222),
            ctx: None,
            effects: Vec::new(),
        };
        cm.restart();
        cm
    }

    pub fn sides(&self) -> &Sides {
        &self.sides
    }

    pub fn alignment(&self) -> Alignment {
        self.alignment
    }

    /// The rows worked out so far (the last finished computation).
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The background work is running.
    #[cfg(test)]
    pub fn is_computing(&self) -> bool {
        self.job.is_some()
    }

    /// Line the sides up at another offset.
    pub fn set_alignment(&mut self, alignment: Alignment) {
        if alignment != self.alignment {
            self.alignment = alignment;
            self.offset_text = offset_text(alignment.offset);
            self.offset_problem = None;
            self.restart();
        }
    }

    /// A side's bytes changed (an edit, undo, or another version).
    pub fn set_bytes(&mut self, which: Which, bytes: Arc<Vec<u8>>) {
        let side = self.sides.get_mut(which);
        if Arc::ptr_eq(&side.bytes, &bytes) {
            return;
        }
        if *side.bytes == *bytes {
            // Nothing changed, but keep the caller's copy: it is handed over
            // again every frame, and the pointer test above then settles it.
            side.bytes = bytes;
            return;
        }
        // Matching used each project's Original where available. Recalculate
        // values for an edit/undo without discarding those verified positions.
        let same_input =
            !side.reference_is_other_side && side.reference.as_ref().is_some_and(|r| r.len() == side.bytes.len() && r.len() == bytes.len());
        side.bytes = bytes;
        if same_input {
            self.compute(None);
        } else {
            self.restart();
        }
    }

    /// Map indices, selected matches and pending writes belong to the old
    /// definitions. Only windows with stable pack and map IDs can survive.
    pub fn set_sides(&mut self, sides: Sides) {
        self.windows.retain(|w| matches!(w.key, MapKey::Packed(..)));
        self.b_details = sides.b.choice_details();
        self.sides = sides;
        self.rows.clear();
        self.only_b.clear();
        self.rows_version += 1;
        self.choices.clear();
        self.effects.clear();
        self.note = Some("The comparison changed. Review the updated maps before copying.".into());
        self.restart();
    }

    pub(crate) fn set_provider(&mut self, services: Option<le_services::Services>) {
        if self.services.is_some() && services.is_none() {
            self.choices.clear();
            self.restart();
        }
        self.services = services;
    }

    /// Opening, edits and changing the alignment never authorise an upload.
    fn restart(&mut self) {
        self.pairing_revision += 1;
        self.choices.clear();
        self.approved = None;
        self.ticks.clear();
        self.compute(None);
    }

    fn compute(&mut self, provider: Option<le_services::Services>) {
        self.matching = provider.is_some();
        self.rows.clear();
        self.only_b.clear();
        if self.matching {
            self.pairing_revision += 1;
            self.choices.clear();
            self.ticks.clear();
            self.approved = None;
        }
        let previous = self.approved.clone();
        self.rows_version += 1;
        let regional = self.regional;
        if let Some(job) = self.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.generation += 1;
        self.inputs_version += 1;
        let generation = self.generation;
        let progress = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let sides = self.sides.clone();
        let offset = self.alignment.offset;
        let total = sides.a.maps.len();
        let (p, c) = (progress.clone(), cancel.clone());
        #[cfg(test)]
        let hold = self.hold.take();
        // A cancelled job has already been replaced and dropped, so its answer is thrown away.
        let rx = Background::start(self.ctx.clone(), "lt-compare-maps", move || {
            #[cfg(test)]
            if let Some(hold) = hold {
                let _ = hold.recv_timeout(crate::tests::PATIENCE);
            }
            let start = Instant::now();
            (|| {
                let proposals = if let Some(service) = provider {
                    let request = le_services::matching::Request {
                        left: sides.a.match_bytes(),
                        right: sides.b.match_bytes(),
                        left_maps: &sides.a.maps,
                        right_maps: &sides.b.maps,
                        offset,
                        regional,
                        retain_inputs: true,
                    };
                    let mut report = service.match_maps(&request, c.clone())?;
                    request.validate(&report)?;
                    check_pack_matches(&sides, &mut report.matches);
                    Some(Arc::new(report.matches))
                } else {
                    previous
                };
                let rows = compute_rows(&sides, proposals.as_deref().map(Vec::as_slice), &p, &c).ok_or("Cancelled")?;
                Ok(Done { generation, rows, ms: start.elapsed().as_secs_f64() * 1e3 })
            })()
        });
        self.job = Some(Job { generation, rx, progress, total, cancel });
    }

    /// Take finished background work.
    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        match job.rx.poll() {
            Some(Ok(Err(e))) => {
                self.job = None;
                self.note = Some(e);
                self.restart();
            }
            // Not started again: a failed start would fail every frame.
            Some(Err(failed)) => {
                self.job = None;
                self.note = Some(failed.message("Comparing the maps stopped without an answer."));
            }
            Some(Ok(Ok(done))) => {
                let current = done.generation == job.generation;
                self.job = None;
                if current {
                    self.install(done);
                }
            }
            None => {}
        }
    }

    fn install(&mut self, done: Done) {
        if self.matching {
            self.approved = Some(Arc::new(done.rows.iter().map(|r| r.matched.clone()).collect()));
            self.note = Some("Review proposed pairs and resolve ambiguous matches before transfer.".into());
        }
        self.matching = false;
        self.rows = done.rows;
        self.computed_ms = Some(done.ms);
        let picks: Vec<(usize, BPlace)> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| matches!(r.row.how, How::Ambiguous | How::NotFound))
            .filter_map(|(i, r)| self.choices.get(&r.key).map(|p| (i, *p)))
            .collect();
        for (i, place) in picks {
            self.apply_pick(i, place);
        }
        // Bind after replaying manual choices. A byte refresh can keep the
        // same pair, while a new automatic match can switch the recipient.
        for w in &mut self.windows {
            let place = self.rows.iter().find(|r| r.key == w.key).and_then(|r| r.row.b);
            w.bind_recipient(self.sides.b.recipient(place));
        }
        self.update_only_b();
        self.rows_version += 1;
    }

    fn update_only_b(&mut self) {
        self.only_b = compare::unmatched_b(self.sides.b.maps.len(), self.rows.iter().map(|r| &r.matched));
    }

    /// Explicit opt-in to synthetic gateway replies in the comparison fixtures.
    #[cfg(test)]
    pub fn match_fixture(&mut self) {
        let (_, service) = le_services::testing::FakeServices::new().shared();
        self.compute(Some(service));
        self.wait();
    }

    /// Wait for the background work (tests).
    #[cfg(test)]
    pub fn wait(&mut self) {
        while let Some(job) = self.job.take() {
            if let Some(Ok(Ok(done))) = job.rx.wait(Duration::from_secs(60)) {
                if done.generation == job.generation {
                    self.install(done);
                } else {
                    self.job = Some(job);
                }
            }
        }
    }

    /// Choose or revise a manual or ambiguous pair, retaining it across byte refreshes.
    pub fn pick(&mut self, a: usize, place: BPlace) {
        let Some(i) = self.rows.iter().position(|r| r.row.a == a) else { return };
        if (self.rows[i].picked && self.rows[i].row.b == Some(place)) || !self.apply_pick(i, place) {
            return;
        }
        self.choices.insert(self.rows[i].key.clone(), place);
        self.pair_changed(i);
    }

    /// Restore just this row to the original proposal, leaving other picks alone.
    pub(super) fn clear_pick(&mut self, a: usize) {
        let Some(i) = self.rows.iter().position(|r| r.row.a == a && r.picked) else { return };
        let m = self.approved.as_ref().and_then(|ms| ms.get(a)).cloned().unwrap_or_else(|| unmatched(a));
        let Some(row) = self.recalculate(&m) else { return };
        let r = &mut self.rows[i];
        self.choices.remove(&r.key);
        r.row = row;
        r.matched = m;
        r.picked = false;
        self.pair_changed(i);
    }

    fn pair_changed(&mut self, i: usize) {
        self.pairing_revision += 1;
        if let Some(w) = self.windows.iter_mut().find(|w| w.key == self.rows[i].key) {
            w.bind_recipient(self.sides.b.recipient(self.rows[i].row.b));
        }
        self.update_only_b();
        self.rows_version += 1;
    }

    /// Work row `i` out again at `place`.
    fn apply_pick(&mut self, i: usize, place: BPlace) -> bool {
        let s = &self.sides;
        let r = &self.rows[i];
        let allowed = if r.manual() {
            place.map.and_then(|i| s.b.maps.get(i)).is_some_and(|m| m.address == place.address)
        } else {
            r.row.how == How::Ambiguous && r.matched.alternatives.contains(&place)
        };
        if !allowed {
            return false;
        }
        let Some(am) = s.a.maps.get(r.row.a) else { return false };
        let (a_img, b_img) = (s.a.match_bytes(), s.b.match_bytes());
        let same = match place.map.and_then(|m| s.b.maps.get(m)) {
            Some(bm) => compare::same_structure(am, a_img, bm, b_img),
            None => compare::moved(am, place.address as i64 - am.address as i64)
                .is_some_and(|bm| compare::same_structure(am, a_img, &bm, b_img)),
        };
        let mut m = r.matched.clone();
        m.how = How::ByStructure; // a found route, so the core reads B's values
        m.b = Some(place);
        m.same_structure = same;
        let Some(mut row) = self.recalculate(&m) else { return false };
        row.how = How::Ambiguous;
        m.how = How::Ambiguous;
        let r = &mut self.rows[i];
        r.row = row;
        r.matched = m;
        r.picked = true;
        true
    }

    fn recalculate(&self, m: &MapMatch) -> Option<MapRow> {
        let (a, b) = (&self.sides.a, &self.sides.b);
        compare::donor_changes_with_maps(
            &a.maps,
            &b.maps,
            std::slice::from_ref(m),
            &a.bytes,
            a.reference.as_deref().map(Vec::as_slice),
            &b.bytes,
            b.reference.as_deref().map(Vec::as_slice),
        )
        .pop()
    }

    /// Tick or untick A's map `a`.
    pub fn set_ticked(&mut self, a: usize, on: bool) {
        if a >= self.sides.a.maps.len() {
            return;
        }
        let key = self.sides.a.key(a);
        if on {
            self.ticks.insert(key);
        } else {
            self.ticks.remove(&key);
        }
    }

    /// The ticked maps, for Import changes.
    pub fn ticked(&self) -> Vec<TickedMap> {
        self.rows
            .iter()
            .filter(|r| self.ticks.contains(&r.key))
            .filter_map(|r| {
                let am = self.sides.a.maps.get(r.row.a)?.clone();
                Some(TickedMap { a: r.row.a, how: r.row.how, b_map: self.b_map(r), same_structure: r.matched.same_structure, a_map: am })
            })
            .collect()
    }

    /// "Send to Import changes": hands the ticked maps on, with a note.
    pub fn send_to_import(&mut self) {
        let maps = self.ticked();
        if maps.is_empty() {
            self.note = Some("Tick the maps to send first.".into());
            return;
        }
        let (n, s) = (maps.len(), if maps.len() == 1 { "" } else { "s" });
        self.note = Some(format!("{n} map{s} sent to Import changes."));
        self.effects.push(Effect::Import(maps, self.pairing_revision));
    }

    /// The map as it lies in B for this row.
    pub(crate) fn b_map(&self, r: &Row) -> Option<MapDef> {
        let b = r.row.b?;
        // A real B definition owns its conversion, bounds and permissions.
        // Only an inferred location borrows the donor's layout.
        if let Some(index) = b.map {
            return self.sides.b.maps.get(index).cloned();
        }
        let am = self.sides.a.maps.get(r.row.a)?;
        if !r.comparable() {
            return None;
        }
        let mut inferred = compare::moved(am, b.address as i64 - am.address as i64)?;
        inferred.element_id.clone_from(&self.sides.b.element_id);
        Some(inferred)
    }

    /// The complete filtered report. Recipient-only definitions are distinct
    /// from donor indices, even when both lists start at index zero.
    fn shown(&mut self) -> &[ReportIndex] {
        // Compared by reference: this runs every frame, and only a new list needs its own copy of the search text.
        let current = self.shown_key.as_ref().is_some_and(|(version, filter, search, sort, descending)| {
            (*version, *filter, search, *sort, *descending) == (self.rows_version, self.filter, &self.search, self.sort, self.descending)
        });
        if !current {
            let rows = &self.rows;
            let sides = &self.sides;
            let needle = self.search.trim().to_lowercase();
            let hex = needle.trim_start_matches("0x");
            let mut v: Vec<ReportIndex> =
                rows.iter().enumerate().filter(|(_, r)| self.filter.keeps(r)).map(|(i, _)| ReportIndex::Donor(i)).collect();
            if matches!(self.filter, Filter::OnlyInB | Filter::All) {
                v.extend(self.only_b.iter().copied().map(ReportIndex::OnlyB));
            }
            if !needle.is_empty() {
                let address_matches = |address: u64| !hex.is_empty() && format!("{address:x}").contains(hex);
                let matches = |m: &MapDef| {
                    m.name.to_lowercase().contains(&needle)
                        || m.symbol.to_lowercase().contains(&needle)
                        || m.folder.to_lowercase().contains(&needle)
                        || address_matches(m.address)
                };
                v.retain(|i| {
                    i.map(rows, sides).is_some_and(matches)
                        || i.row(rows)
                            .and_then(|r| r.row.b)
                            .is_some_and(|b| b.map.and_then(|j| sides.b.maps.get(j)).map_or_else(|| address_matches(b.address), matches))
                });
            }
            let tri = |b: Option<bool>| match b {
                Some(true) => 0,
                Some(false) => 1,
                None => 2,
            };
            match self.sort {
                Column::Map => v.sort_by_cached_key(|i| i.map(rows, sides).map(|m| m.name.to_lowercase())),
                Column::ChangedInA => {
                    v.sort_by_key(|i| i.row(rows).map(|r| (r.row.changed_in_a.unwrap_or(0), r.row.axes_changed_in_a == Some(true))))
                }
                Column::FoundInB => v.sort_by_key(|i| match i {
                    ReportIndex::Donor(k) => (how_order(&rows[*k]), rows[*k].row.b.map_or(u64::MAX, |b| b.address)),
                    ReportIndex::OnlyB(k) => (u8::MAX, sides.b.maps[*k].address),
                }),
                Column::BVsARef => v.sort_by_key(|i| tri(i.row(rows).and_then(|r| r.row.b_equals_a_ref))),
                Column::BVsA => v.sort_by_key(|i| tri(i.row(rows).and_then(|r| r.row.b_equals_a))),
                Column::Bytes => v.sort_by_key(|i| tri(i.row(rows).and_then(|r| r.row.equal_bytes))),
                Column::Delta => {
                    let delta = |i: &ReportIndex| i.row(rows).and_then(|r| r.row.max_abs_delta).unwrap_or(-1.0);
                    v.sort_by(|x, y| delta(x).total_cmp(&delta(y)));
                }
            }
            if self.descending {
                v.reverse();
            }
            self.shown = Arc::new(v);
            self.shown_key = Some((self.rows_version, self.filter, self.search.clone(), self.sort, self.descending));
        }
        &self.shown
    }

    fn shown_donors(&mut self) -> Vec<usize> {
        self.shown()
            .iter()
            .filter_map(|i| match i {
                ReportIndex::Donor(k) => Some(*k),
                ReportIndex::OnlyB(_) => None,
            })
            .collect()
    }

    /// Open the two-sided window for A's map `a` (or bring it back).
    pub fn open_window(&mut self, a: usize) {
        let Some(m) = self.sides.a.maps.get(a) else { return };
        let key = self.sides.a.key(a);
        if let Some(w) = self.windows.iter_mut().find(|w| w.key == key) {
            w.open = true;
            return;
        }
        let place = self.rows.iter().find(|r| r.key == key).and_then(|r| r.row.b);
        self.windows.push(PairWindow {
            key,
            recipient: self.sides.b.recipient(place),
            scales: Default::default(),
            view: if m.rows > 1 && m.columns > 1 { PairView::Table } else { PairView::Curve },
            stacked: false,
            along: Along::Rows,
            cursor: (0, 0),
            dragging: [None, None],
            yaw: 0.6,
            pitch: 0.9,
            physical: true,
            open: true,
            note: None,
            hover: None,
            worked: None,
        });
    }

    /// Both sides as images, current bytes against the side's reference.
    fn images(&mut self) -> (Arc<Image>, Arc<Image>) {
        if self.images.as_ref().is_none_or(|(v, ..)| *v != self.inputs_version) {
            let img = |s: &SideInput| {
                let cur = s.bytes.to_vec();
                let base = s.reference.as_ref().filter(|r| r.len() == cur.len()).map_or_else(|| cur.clone(), |r| r.to_vec());
                Arc::new(Image::with_baseline(base, cur).expect("same length"))
            };
            self.images = Some((self.inputs_version, img(&self.sides.a), img(&self.sides.b)));
        }
        let (_, a, b) = self.images.as_ref().unwrap();
        (a.clone(), b.clone())
    }

    /// The list window and the map windows. Returns what the caller must do.
    pub fn show(&mut self, ctx: &egui::Context) -> Vec<Effect> {
        if self.ctx.is_none() {
            self.ctx = Some(ctx.clone());
        }
        self.poll();
        if self.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.open {
            let mut open = true;
            dialog::window(ctx, "Compare maps")
                .id(egui::Id::unique("compare-maps"))
                .open(&mut open)
                .default_size([1100.0, 620.0])
                .show(ctx, |ui| self.list(ui));
            self.open = open;
            if !open && self.matching {
                self.restart();
            }
        }
        let mut windows = std::mem::take(&mut self.windows);
        for w in &mut windows {
            if w.open {
                self.pair_window(ctx, w);
            }
        }
        windows.retain(|w| w.open);
        self.windows = windows;
        std::mem::take(&mut self.effects)
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("compare-maps-sides").num_columns(2).show(ui, |ui| {
            for w in [Which::A, Which::B] {
                let s = self.sides.get(w);
                crate::kit::side_badge(ui, w.name(), true);
                let ro = if s.read_only { "  (read-only)" } else { "" };
                let title = format!("{}  against {}{ro}  ·  {} maps", s.title, s.reference_name, s.maps.len());
                ui.add(egui::Label::new(&title).truncate()).on_hover_text(title);
                ui.end_row();
            }
        });
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Offset of B (hex)");
            let r = ui
                .add(egui::TextEdit::singleline(&mut self.offset_text).font(egui::TextStyle::Monospace).desired_width(110.))
                .labelled_by(label.id);
            if r.lost_focus() {
                match parse_offset(&self.offset_text) {
                    Some(o) if o != self.alignment.offset => {
                        self.set_alignment(Alignment { offset: o });
                        self.effects.push(Effect::Alignment(self.alignment));
                    }
                    Some(_) => self.offset_problem = None,
                    None => self.offset_problem = Some("Type the offset in hex, e.g. 800 or -1A0.".into()),
                }
            }
            if self.matching {
                if ui.button("Cancel matching").clicked() {
                    self.restart();
                }
            } else if let Some(service) = &self.services {
                ui.checkbox(&mut self.regional, "Find regional offsets");
                if ui
                    .add_enabled(!self.sides.a.maps.is_empty(), egui::Button::new("Match maps"))
                    .on_hover_text("Send both images and enabled map definitions to your online service. Each side uses its own reference when available, otherwise its current bytes.")
                    .clicked()
                {
                    self.compute(Some(service.clone()));
                }
            } else {
                ui.weak("Choose known maps manually or sign in for automatic matching.");
            }
            if let Some(p) = &self.offset_problem {
                ui.colored_label(ui.visuals().error_fg_color, p);
            }
            ui.separator();
            match &self.job {
                Some(job) => {
                    let done = job.progress.load(Ordering::Relaxed).min(job.total);
                    ui.add(egui::Spinner::new());
                    let pct = (done * 100).checked_div(job.total).unwrap_or(0);
                    ui.label(format!("Matching maps… {done} of {} ({pct} %)", job.total));
                    if !self.rows.is_empty() {
                        ui.weak("Waiting for verified results");
                    }
                }
                None => {
                    if let Some(ms) = self.computed_ms {
                        ui.weak(format!("{} results in {ms:.0} ms", self.rows.len() + self.only_b.len()));
                    }
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            for f in [
                Filter::ChangedInA,
                Filter::DifferentBetweenSides,
                Filter::DifferentBytes,
                Filter::NotFoundInB,
                Filter::OnlyInB,
                Filter::Ambiguous,
                Filter::Incompatible,
                Filter::All,
            ] {
                let n = self.rows.iter().filter(|r| f.keeps(r)).count()
                    + if matches!(f, Filter::All | Filter::OnlyInB) { self.only_b.len() } else { 0 };
                ui.selectable_value(&mut self.filter, f, format!("{} ({n})", f.label()));
            }
            ui.separator();
            let label = ui.label("Search");
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("name, symbol, folder or address").desired_width(220.0))
                .labelled_by(label.id);
        });
        ui.horizontal_wrapped(|ui| {
            let any_shown = self.shown().iter().any(|i| matches!(i, ReportIndex::Donor(_)));
            if ui
                .add_enabled(any_shown && self.job.is_none(), egui::Button::new("Tick all shown"))
                .on_hover_text("Select the displayed maps from A for Import changes")
                .clicked()
            {
                for i in self.shown_donors() {
                    let a = self.rows[i].row.a;
                    self.set_ticked(a, true);
                }
            }
            if ui.button("Untick all").clicked() {
                self.ticks.clear();
            }
            let n = self.rows.iter().filter(|r| self.ticks.contains(&r.key)).count();
            if dialog::primary(ui, &format!("Send to Import changes ({n})"), n > 0 && self.job.is_none())
                .on_hover_text("Hand the ticked maps to Import changes")
                .clicked()
            {
                self.send_to_import();
            }
            if let Some(n) = &self.note {
                ui.label(n);
            }
        });
        ui.separator();
        self.table(ui);
    }

    fn table(&mut self, ui: &mut egui::Ui) {
        if self.rows.is_empty() && self.only_b.is_empty() {
            ui.weak(if self.job.is_some() { "Matching maps…" } else { "Neither side has maps in its enabled packs." });
            return;
        }
        self.shown();
        let shown = self.shown.clone();
        if shown.is_empty() {
            ui.weak("No maps fit this filter.");
            return;
        }
        #[cfg(test)]
        {
            self.drawn = shown.as_ptr() as usize;
        }
        let row_h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        let mut clicked_header = None;
        let mut open = None;
        let mut ticks: Vec<(usize, bool)> = Vec::new();
        let mut picks: Vec<(usize, Option<BPlace>)> = Vec::new();
        let sides = &self.sides;
        let b_maps = &self.sides.b.maps;
        let rows = &self.rows;
        let ticked = &self.ticks;
        // egui otherwise sizes a newly opened table to its shortest sample rows,
        // leaving almost all available space to the final numeric column.
        let sizing = ui.is_sizing_pass();
        let scale = (ui.available_width() / 1080.).min(1.);
        let column = |width: f32, min: f32| {
            let initial = (width * scale).max(min);
            Width::initial(initial).at_least(if sizing { initial } else { min }).clip(true)
        };
        TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .sense(Sense::click())
            .auto_shrink([false, false])
            .column(Width::exact(24.0))
            .column(column(228., 80.))
            .column(column(114., 50.))
            .column(column(200., 80.))
            .column(column(108., 50.))
            .column(column(92., 50.))
            .column(column(78., 50.))
            .column(Width::remainder().at_least(60.0))
            .header(row_h + 2.0, |mut header| {
                header.col(|_| {});
                for c in Column::ALL {
                    header.col(|ui| {
                        ui.horizontal(|ui| {
                            if ui.add(egui::Button::new(RichText::new(c.label()).strong()).frame(false)).on_hover_text(c.tip()).clicked() {
                                clicked_header = Some(c);
                            }
                            if c == self.sort {
                                sort_arrow(ui, self.descending);
                            }
                        });
                    });
                }
            })
            .body(|body| {
                body.rows(row_h, shown.len(), |mut trow| {
                    let index = shown[trow.index()];
                    let Some(m) = index.map(rows, sides) else { return };
                    let Some(r) = index.row(rows) else {
                        trow.col(|_| {});
                        trow.col(|ui| {
                            ui.add(egui::Label::new(RichText::new(&m.name).strong()).truncate()).on_hover_text(format!(
                                "{} · {} · {} at {:X} · {}",
                                m.name,
                                m.symbol,
                                m.folder,
                                m.address,
                                m.size_text()
                            ));
                        });
                        trow.col(|ui| {
                            ui.weak("–");
                        });
                        trow.col(|ui| {
                            ui.label(format!("B only · {:X}", m.address))
                                .on_hover_text("This definition has no match in A. It cannot be selected for import.");
                        });
                        for _ in 0..4 {
                            trow.col(|ui| {
                                ui.weak("–");
                            });
                        }
                        return;
                    };
                    let mut on = ticked.contains(&r.key);
                    let mut name_clicked = false;
                    trow.col(|ui| {
                        let name = format!("Tick {}", m.name);
                        let resp = ui.checkbox(&mut on, "");
                        resp.widget_info(move || egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &name));
                        if resp.changed() {
                            ticks.push((r.row.a, on));
                        }
                    });
                    trow.col(|ui| {
                        ui.horizontal(|ui| {
                            let resp = ui.add(egui::Label::new(RichText::new(&m.name).strong()).sense(Sense::click()).truncate());
                            if resp.double_clicked() {
                                name_clicked = true;
                            }
                            let mut extra = Vec::new();
                            if !m.symbol.is_empty() {
                                extra.push(m.symbol.as_str());
                            }
                            if !m.folder.is_empty() {
                                extra.push(m.folder.as_str());
                            }
                            if !extra.is_empty() {
                                ui.add(egui::Label::new(RichText::new(extra.join(" · ")).weak()).truncate());
                            }
                        })
                        .response
                        .on_hover_text(format!("{} at {:X}, {}", m.name, m.address, m.size_text()));
                    });
                    trow.col(|ui| {
                        ui.label(changed_text(&r.row));
                    });
                    trow.col(|ui| found_cell(ui, r, b_maps, &self.b_details, &mut picks));
                    trow.col(|ui| {
                        let (t, tip) = match r.row.b_equals_a_ref {
                            Some(true) => ("same", "B's cells and axes match A's reference"),
                            Some(false) => ("differs", "B's cells or axes differ from A's reference"),
                            None => ("–", "No comparable reference values"),
                        };
                        ui.label(t).on_hover_text(tip);
                    });
                    trow.col(|ui| {
                        let (t, tip) = match r.row.b_equals_a {
                            Some(true) => ("same", "B already holds A's values and breakpoints"),
                            Some(false) => ("differs", "B's cells or axes differ from A's"),
                            None if r.row.unit_issue.is_some() => ("Check units", "Units need review"),
                            None => ("–", "No comparable values"),
                        };
                        ui.label(t).on_hover_text(r.row.unit_issue.as_deref().or(r.row.unit_note.as_deref()).unwrap_or(tip));
                    });
                    trow.col(|ui| {
                        ui.label(bytes_text(&r.row)).on_hover_text(Column::Bytes.tip());
                    });
                    trow.col(|ui| {
                        let unit = r.row.b.and_then(|p| p.map).and_then(|i| b_maps.get(i)).unwrap_or(m).unit.trim();
                        ui.label(delta_text(&r.row, unit)).on_hover_text(r.row.unit_note.as_deref().unwrap_or(Column::Delta.tip()));
                    });
                    if trow.response().double_clicked() || name_clicked {
                        open = Some(r.row.a);
                    }
                });
            });
        if let Some(c) = clicked_header {
            if c == self.sort {
                self.descending = !self.descending;
            } else {
                self.sort = c;
                self.descending = matches!(c, Column::ChangedInA | Column::Delta);
            }
        }
        for (a, on) in ticks {
            self.set_ticked(a, on);
        }
        for (a, place) in picks {
            match place {
                Some(place) => self.pick(a, place),
                None => self.clear_pick(a),
            }
        }
        if let Some(a) = open {
            self.open_window(a);
        }
    }

    fn worked_from(&self, scales: &[String; 2]) -> WorkedFrom {
        WorkedFrom { rows: self.rows_version, inputs: self.inputs_version, scales: scales.clone(), higher: self.higher, lower: self.lower }
    }

    /// Work out what the window of row `ri` shows. A scale that a map does not
    /// have is cleared from `scales`.
    fn work_out(&self, ri: usize, scales: &mut [String; 2], a_img: &Image, b_img: &Image) -> Option<Worked> {
        let mut r = self.rows[ri].clone();
        let native_a = self.sides.a.maps.get(r.row.a).cloned()?;
        let native_b = self.b_map(&r);
        let s = &self.sides;
        let projected = |m: &MapDef, scale: &mut String| {
            m.in_scale(scale).unwrap_or_else(|_| {
                scale.clear();
                m.clone()
            })
        };
        let am = projected(&native_a, &mut scales[0]);
        let b_def = native_b.as_ref().map(|m| projected(m, &mut scales[1]));
        let using_scale = scales.iter().any(|s| !s.is_empty());
        let native_review = native_b.as_ref().is_some_and(|b| transfer::unit_review(&native_a, b).map_or(true, |u| u.needs_review()));
        if using_scale && let Some(b) = &b_def {
            // Recompute this window's numbers only. The list keeps its own
            // stored definition and matching decisions.
            let mut matched = r.matched.clone();
            matched.a = 0;
            matched.how = if r.picked { How::ByStructure } else { r.row.how };
            matched.b = Some(BPlace { map: Some(0), address: b.address });
            let mut row = compare::donor_changes_with_maps(
                std::slice::from_ref(&am),
                std::slice::from_ref(b),
                &[matched],
                &s.a.bytes,
                s.a.reference.as_ref().map(|x| x.as_slice()),
                &s.b.bytes,
                s.b.reference.as_ref().map(|x| x.as_slice()),
            )
            .remove(0);
            row.a = r.row.a;
            row.b = r.row.b;
            r.row = row;
        }
        let comparable = r.comparable() || r.row.b_equals_a.is_some();
        let units = b_def.as_ref().filter(|_| comparable).and_then(|bm| transfer::unit_review(&am, bm).ok());
        let va = compare::map_values(&am, &s.a.bytes, 0);
        let va_ref = s.a.reference.as_ref().map(|x| compare::map_values(&am, x, 0));
        let (vb, vb_ref) = if let Some(bm) = b_def.as_ref().filter(|_| comparable) {
            (Some(compare::map_values(bm, &s.b.bytes, 0)), s.b.reference.as_ref().map(|x| compare::map_values(bm, x, 0)))
        } else {
            (None, None)
        };
        let a_in_b = units.as_ref().map(|u| converted(&va, u));
        let span = a_in_b.as_ref().zip(vb.as_ref()).map_or(1.0, |(a, b)| compare::decoded_span(&am, a, b));
        let fills = |sign: f64| -> Vec<Color32> {
            let Some((a, b)) = a_in_b.as_ref().zip(vb.as_ref()) else { return vec![Color32::TRANSPARENT; va.len()] };
            a.iter()
                .zip(b)
                .map(|(x, y)| {
                    shade_colour(
                        compare::shade(x.zip(*y).map(|(x, y)| sign * compare::physical_delta(x, y)), span),
                        self.higher,
                        self.lower,
                    )
                })
                .collect()
        };
        let fills_a = fills(-1.0);
        let fills_b = fills(1.0);
        let unit = b_def.as_ref().map_or("", |b| b.unit.trim());
        let a_ro = s.a.read_only || am.check_writable().is_err();
        let b_ro = s.b.read_only || b_def.as_ref().is_none_or(|map| map.check_writable().is_err());
        let a_title = format!("A: {} (against {})  {}", s.a.title, s.a.reference_name, am.unit);
        let b_title = format!("B: {} (against {})  {unit}", s.b.title, s.b.reference_name);
        let mut place = match r.row.b {
            Some(b) if r.picked => format!("at {:X} in B, selected manually", b.address),
            Some(b) => format!("at {:X} in B, {}", b.address, r.row.how.label()),
            None if r.row.how == How::Ambiguous => "Multiple candidates in B. Choose a match in the list.".into(),
            None => "A only".into(),
        };
        if let Some(detail) = r.row.b.and_then(|b| b.map).and_then(|i| self.b_details.get(&i)) {
            place.push_str(detail);
        }
        let found = r.found();
        let panes = [
            pane_data(&am, a_img, b_def.as_ref().filter(|_| found), b_img),
            b_def.as_ref().map_or_else(PaneData::default, |bm| pane_data(bm, b_img, found.then_some(&am), a_img)),
        ];
        let title = format!("{} — A and B", am.name);
        Some(Worked {
            from: self.worked_from(scales),
            r,
            native_a,
            native_b,
            am,
            b_def,
            using_scale,
            native_review,
            comparable,
            units,
            va,
            va_ref,
            vb,
            vb_ref,
            a_in_b,
            fills_a,
            fills_b,
            a_ro,
            b_ro,
            title,
            a_title,
            b_title,
            place,
            panes,
        })
    }

    fn pair_window(&mut self, ctx: &egui::Context, w: &mut PairWindow) {
        let Some(ri) = self.rows.iter().position(|r| r.key == w.key) else {
            if self.job.is_none() {
                w.open = false;
            }
            return;
        };
        let (a_img, b_img) = self.images();
        let from = self.worked_from(&w.scales);
        if w.worked.as_ref().is_none_or(|d| d.from != from) {
            w.worked = self.work_out(ri, &mut w.scales, &a_img, &b_img).map(Arc::new);
        }
        let Some(worked) = w.worked.clone() else { return };
        let Worked { r, native_a, native_b, am, b_def, units, va, va_ref, vb, vb_ref, a_in_b, fills_a, fills_b, .. } = &*worked;
        let Worked { title, a_title, b_title, place, panes, .. } = &*worked;
        let &Worked { using_scale, native_review, comparable, a_ro, b_ro, .. } = &*worked;
        let unit = b_def.as_ref().map_or("", |b| b.unit.trim());
        let s = &self.sides;
        let hover_text = |i: usize| -> String {
            let f = |v: Option<f64>| v.map_or_else(|| "–".to_string(), fmt_num);
            let mut t = format!(
                "A {} {}   A-ref {}",
                f(va.get(i).copied().flatten()),
                am.unit,
                f(va_ref.as_ref().and_then(|v| v.get(i).copied().flatten()))
            );
            if let (Some(b), Some(a), Some(u)) = (&vb, &a_in_b, &units) {
                t.push_str(&format!(
                    "\nB {} {unit}   B-ref {}",
                    f(b.get(i).copied().flatten()),
                    f(vb_ref.as_ref().and_then(|v| v.get(i).copied().flatten()))
                ));
                if let (Some(x), Some(y)) = (a.get(i).copied().flatten(), b.get(i).copied().flatten()) {
                    let d = compare::physical_delta(x, y);
                    let pct =
                        if x != 0.0 && u.ratio_refusal.is_none() { format!(" ({:+.1} %)", d / x.abs() * 100.0) } else { String::new() };
                    t.push_str(&format!("\nB − A {} {unit}{pct}", fmt_signed(d)));
                }
            }
            t
        };
        let mut write = None;
        let mut open = w.open;
        dialog::window(ctx, title.clone())
            .id(egui::Id::unique(("compare-pair", &w.key)))
            .open(&mut open)
            .default_size([900.0, 520.0])
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.weak(place);
                    ui.separator();
                    for (v, label) in [(PairView::Table, "Table"), (PairView::Curve, "2D"), (PairView::Surface, "3D")] {
                        ui.selectable_value(&mut w.view, v, label);
                    }
                    ui.separator();
                    ui.selectable_value(&mut w.stacked, false, "Side by side");
                    ui.selectable_value(&mut w.stacked, true, "One above the other");
                    if w.view == PairView::Surface {
                        ui.checkbox(&mut w.physical, "Physical spacing")
                            .on_hover_text("Compare on one shared physical domain, including unequal grids");
                    }
                    if w.view == PairView::Curve {
                        ui.separator();
                        ui.selectable_value(&mut w.along, Along::Rows, "Rows");
                        ui.selectable_value(&mut w.along, Along::Columns, "Columns");
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for (i, m) in [Some(native_a), native_b.as_ref()].into_iter().enumerate() {
                        let Some(m) = m else { continue };
                        let selected = &mut w.scales[i];
                        let label = if selected.is_empty() { "Definition" } else { selected.as_str() };
                        egui::ComboBox::from_label(["Scale A", "Scale B"][i])
                            .selected_text(format!("{} · {label}", ["A", "B"][i]))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(selected, String::new(), "Definition");
                                ui.selectable_value(selected, "Raw".to_owned(), "Raw");
                                for scale in &m.scales {
                                    ui.selectable_value(selected, scale.name.clone(), &scale.name);
                                }
                            });
                    }
                    if using_scale {
                        ui.weak("The selected scales apply to this window and its copy buttons.");
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if let Some(issue) = &r.row.unit_issue {
                        ui.colored_label(ui.visuals().warn_fg_color, issue);
                    } else if let Some(note) = &r.row.unit_note {
                        ui.weak(note);
                    }
                    if let Some(equal) = r.row.b_equals_a {
                        ui.label(if equal { "Values and axes match" } else { "Values or axes differ" });
                    }
                    if r.row.equal_bytes.is_some() {
                        ui.label(format!("Bytes {}", bytes_text(&r.row))).on_hover_text(Column::Bytes.tip());
                    }
                    if r.row.max_abs_delta.is_some() {
                        ui.label(format!("Max Δ {}", delta_text(&r.row, unit)));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let why_not = |ro: bool, side: &str| -> Option<String> {
                        if self.job.is_some() {
                            Some("Wait for the updated comparison.".into())
                        } else if native_review || units.as_ref().is_some_and(|u| u.needs_review()) || r.row.unit_issue.is_some() {
                            Some("Review the units in Import changes before copying.".into())
                        } else if !r.comparable() {
                            Some("The map is not found in B with the same structure, so its values cannot be copied cell for cell.".into())
                        } else if ro {
                            Some(format!("Side {side} is read-only."))
                        } else {
                            None
                        }
                    };
                    let refuse_b = why_not(b_ro, "B");
                    let refuse_a = why_not(a_ro, "A");
                    let ra = dialog::secondary(ui, "Use A's values", refuse_b.is_none())
                        .on_hover_text("Copy this map's values from A into B, as one undo step on B");
                    let ra = match &refuse_b {
                        Some(why) => ra.on_disabled_hover_text(why),
                        None => ra,
                    };
                    if ra.clicked()
                        && let Some(bm) = &b_def
                    {
                        write = Some(Write::prepare(Which::B, am, bm, r.row.b.is_some_and(|b| b.map.is_some()), &a_img, &b_img, &s.b.maps));
                    }
                    let rb = dialog::secondary(ui, "Use B's values", refuse_a.is_none())
                        .on_hover_text("Copy this map's values from B into A, as one undo step on A");
                    let rb = match &refuse_a {
                        Some(why) => rb.on_disabled_hover_text(why),
                        None => rb,
                    };
                    if rb.clicked()
                        && let Some(bm) = &b_def
                    {
                        write = Some(Write::prepare(Which::A, bm, am, true, &b_img, &a_img, &s.a.maps));
                    }
                    if let Some(why) = refuse_b.as_ref().filter(|_| comparable) {
                        ui.weak(why);
                    }
                    if let Some(n) = &w.note {
                        ui.label(n);
                    }
                });
                legend(ui, self.higher, self.lower);
                ui.separator();
                let avail = ui.available_size();
                let mut hovered: Option<usize> = None;
                let mut pane = |ui: &mut egui::Ui, which: Which, w: &mut PairWindow| {
                    let (title, map, img, values, fills) = match which {
                        Which::A => (a_title, Some(am), &a_img, Some(va), fills_a),
                        Which::B => (b_title, b_def.as_ref(), &b_img, vb.as_ref(), fills_b),
                    };
                    dialog::heading(ui, title);
                    let Some(map) = map else {
                        ui.weak("Not found in B.");
                        return;
                    };
                    let label = format!("Side {}", which.name());
                    let data = &panes[which.index()];
                    let overlay = data.overlay.as_ref().filter(|_| w.view != PairView::Table).map(|o| Overlay {
                        values: o.values.clone(),
                        xs: o.xs.clone(),
                        ys: o.ys.clone(),
                        colour: if which == Which::A { Color32::from_rgb(230, 190, 40) } else { Color32::from_rgb(80, 200, 220) },
                        label: if which == Which::A { "lines: side B" } else { "lines: side A" },
                        fills,
                    });
                    if values.is_none() && overlay.is_none() {
                        ui.weak("B's own map, shown without comparing.");
                    }
                    let cursor =
                        (w.cursor.0.min((map.rows as usize).saturating_sub(1)), w.cursor.1.min((map.columns as usize).saturating_sub(1)));
                    match w.view {
                        PairView::Table => {
                            let native_tip = |i: usize| {
                                if which == Which::B && values.is_none() {
                                    let cols = map.columns as usize;
                                    map.value_at(img, i / cols, i % cols)
                                        .map_or_else(|| "–".into(), |v| format!("B {} {}", fmt_num(v), map.unit))
                                } else {
                                    hover_text(i)
                                }
                            };
                            if let Some(i) = table_pane(ui, &label, (map, &data.axes), img, fills, cursor, &native_tip)
                                && values.is_some()
                            {
                                hovered = Some(i);
                            }
                        }
                        PairView::Curve => {
                            let action = crate::maps_ui::views::curve_with(
                                ui,
                                map,
                                img,
                                w.along,
                                cursor,
                                &|_, _| false,
                                &mut w.dragging[which.index()],
                                overlay.as_ref(),
                            );
                            if let crate::maps_ui::views::Action::Pick { cell, .. } = action {
                                w.cursor = cell;
                            }
                        }
                        PairView::Surface => {
                            crate::maps_ui::views::surface_with(
                                ui,
                                map,
                                img,
                                &mut w.yaw,
                                &mut w.pitch,
                                cursor,
                                overlay.as_ref(),
                                w.physical,
                            );
                        }
                    }
                };
                if w.stacked {
                    let h = (avail.y / 2.0 - 8.0).max(120.0);
                    ui.allocate_ui(Vec2::new(avail.x, h), |ui| {
                        ui.push_id("pane-a", |ui| pane(ui, Which::A, w));
                    });
                    ui.separator();
                    ui.allocate_ui(Vec2::new(avail.x, h), |ui| {
                        ui.push_id("pane-b", |ui| pane(ui, Which::B, w));
                    });
                } else {
                    ui.columns(2, |cols| {
                        cols[0].push_id("pane-a", |ui| pane(ui, Which::A, w));
                        cols[1].push_id("pane-b", |ui| pane(ui, Which::B, w));
                    });
                }
                if let Some(i) = hovered {
                    w.hover = Some(hover_text(i));
                }
            });
        w.open = open;
        match write {
            Some(Ok(mut wr)) => {
                let target = match wr.to {
                    Which::A => Some(r.row.a),
                    Which::B => r.row.b.and_then(|b| b.map),
                };
                wr.target_pack = target.and_then(|i| self.sides.get(wr.to).pack_id(i)).map(str::to_owned);
                // Admission rechecks the native definition. The computed
                // bytes have already been encoded in the selected scale.
                if using_scale {
                    if wr.to == Which::A {
                        wr.map = native_a.clone();
                    } else if let Some(b) = native_b {
                        wr.map = b.clone();
                    }
                    let labels = w.scales.each_ref().map(|name| if name.is_empty() { "Definition" } else { name.as_str() });
                    wr.planned.label.push_str(&format!(" · A {} / B {}", labels[0], labels[1]));
                }
                w.note = Some(format!("{} sent to side {}.", wr.planned.label, wr.to.name()));
                self.effects.push(Effect::Write(Box::new(wr)));
            }
            Some(Err(reason)) => w.note = Some(reason),
            None => {}
        }
    }
}

/// Byte offset of each cell, row after row.
fn cells_of(map: &MapDef) -> impl Iterator<Item = usize> + '_ {
    (0..map.rows as usize).flat_map(move |r| (0..map.columns as usize).map(move |c| map.cell_offset(r, c)))
}

fn unmatched(a: usize) -> MapMatch {
    MapMatch { a, how: How::NotFound, b: None, alternatives: Vec::new(), same_structure: false }
}

/// A matching service sees flattened definitions. A duplicate ID alone cannot
/// establish a pair across packs. Require a user pick unless the pack agrees.
fn check_pack_matches(sides: &Sides, matches: &mut [MapMatch]) {
    if !matches.iter().any(|m| m.how == How::ById) {
        return;
    }
    let mut duplicates = HashSet::new();
    for side in [&sides.a, &sides.b] {
        let mut seen = HashSet::new();
        for map in side.maps.iter() {
            if !seen.insert(&map.map_id) {
                duplicates.insert(&map.map_id);
            }
        }
    }
    for m in matches.iter_mut().filter(|m| m.how == How::ById) {
        let id = &sides.a.maps[m.a].map_id;
        let same_pack = sides.a.pack_id(m.a).is_some_and(|pack| m.b.and_then(|b| b.map).and_then(|i| sides.b.pack_id(i)) == Some(pack));
        if duplicates.contains(id) && !same_pack {
            *m = MapMatch { how: How::Ambiguous, ..unmatched(m.a) };
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many times this thread has worked rows out (tests).
    static COMPUTED_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Work the rows out for `sides` at `offset`, in chunks. `None` when cancelled.
fn compute_rows(sides: &Sides, proposals: Option<&[MapMatch]>, progress: &AtomicUsize, cancel: &AtomicBool) -> Option<Vec<Row>> {
    #[cfg(test)]
    COMPUTED_HERE.set(COMPUTED_HERE.get() + 1);
    let (a, b) = (&sides.a, &sides.b);
    let a_ref = a.reference.as_deref().map(|v| v.as_slice());
    let b_ref = b.reference.as_deref().map(|v| v.as_slice());
    let mut out = Vec::with_capacity(a.maps.len());
    let mut start = 0;
    while start < a.maps.len() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let end = (start + CHUNK).min(a.maps.len());
        let ms: Vec<MapMatch> = match proposals {
            Some(rows) => rows.get(start..end)?.to_vec(),
            None => (start..end).map(unmatched).collect(),
        };
        let rows = compare::donor_changes_with_maps(&a.maps, &b.maps, &ms, &a.bytes, a_ref, &b.bytes, b_ref);
        for (row, m) in rows.into_iter().zip(ms) {
            let key = a.key(m.a);
            out.push(Row { row, matched: m, picked: false, key });
        }
        progress.store(end, Ordering::Relaxed);
        start = end;
    }
    Some(out)
}

fn how_order(r: &Row) -> u8 {
    if r.picked {
        return 5;
    }
    match r.row.how {
        How::ById => 0,
        How::BySymbol => 1,
        How::ByName => 2,
        How::ByStructure => 3,
        How::ByBytes => 4,
        How::ByAxis => 4,
        How::Ambiguous => 6,
        How::StructureDiffers => 7,
        How::NotFound => 8,
    }
}

fn changed_text(r: &MapRow) -> String {
    let axes = if r.axes_changed_in_a == Some(true) { " + axes" } else { "" };
    match r.changed_in_a {
        None => "–".into(),
        Some(0) if axes.is_empty() => "no".into(),
        Some(0) => "axes".into(),
        Some(n) => format!("{n} of {}{axes}", r.cells),
    }
}

fn bytes_text(r: &MapRow) -> &'static str {
    match r.equal_bytes {
        Some(true) => "same",
        Some(false) => "differ",
        None => "–",
    }
}

fn delta_text(r: &MapRow, unit: &str) -> String {
    let suffix = if unit.is_empty() { String::new() } else { format!(" {unit}") };
    match (r.max_abs_delta, r.max_pct_delta) {
        (Some(d), Some(p)) => format!("{}{suffix}  ·  {p:.1} %", fmt_num(d)),
        (Some(d), None) => format!("{}{suffix}", fmt_num(d)),
        _ => "–".into(),
    }
}

/// The "Found in B" cell, including the complete choice list after a pick.
fn found_cell(ui: &mut egui::Ui, r: &Row, b_maps: &[MapDef], details: &HashMap<usize, String>, picks: &mut Vec<(usize, Option<BPlace>)>) {
    let place_text = |p: &BPlace| match p.map.and_then(|i| b_maps.get(i).map(|m| (i, m))) {
        Some((i, m)) => format!("{:X} ({}){}", p.address, m.name, details.get(&i).map_or("", String::as_str)),
        None => format!("{:X}", p.address),
    };
    match r.row.how {
        How::NotFound if b_maps.is_empty() => {
            ui.weak("A only");
        }
        How::NotFound | How::Ambiguous => {
            let chosen = r.row.b.filter(|_| r.picked);
            let selected = match chosen {
                // Keep the distinguishing part visible in a narrow column.
                Some(b) => match b.map.and_then(|i| details.get(&i)) {
                    Some(detail) => format!("Change{detail} · {:X}", b.address),
                    None => format!("Change · {}", place_text(&b)),
                },
                None if r.manual() => "Choose map in B…".into(),
                None => format!("ambiguous: {} places", r.matched.alternatives.len()),
            };
            let action = if r.picked {
                "Change map"
            } else if r.manual() {
                "Choose map"
            } else {
                "Place"
            };
            let name = format!("{action} in B for row {}", r.row.a);
            let combo = egui::ComboBox::from_id_salt(("compare-pick", &r.key))
                .selected_text(selected)
                .width(ui.available_width())
                .truncate()
                .show_ui(ui, |ui| {
                    if r.picked {
                        if ui.button("Clear pairing").clicked() {
                            picks.push((r.row.a, None));
                            ui.close();
                        }
                        ui.separator();
                    }
                    let mut offer = |p: BPlace| {
                        if ui.selectable_label(r.picked && r.row.b == Some(p), place_text(&p)).clicked() {
                            picks.push((r.row.a, Some(p)));
                        }
                    };
                    if r.manual() {
                        // Share B's definitions instead of storing a copy of this list per donor.
                        for (i, m) in b_maps.iter().enumerate() {
                            offer(BPlace { map: Some(i), address: m.address });
                        }
                    } else {
                        for &p in &r.matched.alternatives {
                            offer(p);
                        }
                    }
                });
            combo.response.widget_info(move || egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &name));
            if let Some(b) = chosen {
                combo.response.on_hover_text(place_text(&b));
            }
        }
        How::StructureDiffers => {
            let t = match r.row.b {
                Some(b) => format!("structure differs ({})", place_text(&b)),
                None => "structure differs".into(),
            };
            ui.weak(t).on_hover_text("A map of B has the same name or symbol but another size, storage or axis");
        }
        how => {
            let Some(b) = r.row.b else {
                ui.weak(how.label());
                return;
            };
            let mut t = format!("{} · {}", place_text(&b), how.label());
            if !r.matched.same_structure {
                t.push_str(", another structure");
            }
            let tip = match r.row.changed_in_b {
                Some(0) if r.row.axes_changed_in_b == Some(true) => "Only the axes differ from B's reference".into(),
                Some(n) if r.row.axes_changed_in_b == Some(true) => format!("{n} cells and the axes differ from B's reference"),
                Some(n) => format!("{n} cells of B differ from B's reference"),
                None => "B has no reference, or the values are not compared".into(),
            };
            ui.label(t).on_hover_text(tip);
        }
    }
}

/// A map's values as a table, coloured against the other side. Returns the
/// cell under the pointer (row after row).
fn table_pane(
    ui: &mut egui::Ui,
    label: &str,
    // The map with its column and row breakpoints.
    (map, [x_vals, y_vals]): (&MapDef, &[Vec<f64>; 2]),
    img: &Image,
    fills: &[Color32],
    cursor: (usize, usize),
    tip: &dyn Fn(usize) -> String,
) -> Option<usize> {
    let (rows, cols) = (map.rows as usize, map.columns as usize);
    let font = FontId::monospace(12.0);
    let char_w = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
    let row_h = 18.0;
    let fmt_axis = |v: f64| if v.is_nan() { "–".to_string() } else { fmt_num(v) };
    let axis_chars = x_vals.iter().map(|v| fmt_axis(*v).len()).max().unwrap_or(1);
    let cell_w = (map.cell_chars(Show::Current).max(axis_chars).max(3) as f32 + 1.5) * char_w;
    let head_w = (y_vals.iter().map(|v| fmt_axis(*v).len()).max().unwrap_or(1).max(3) as f32 + 1.5) * char_w;
    let total = Vec2::new(head_w + cols as f32 * cell_w, row_h * (rows as f32 + 1.0));
    let visuals = ui.visuals().clone();
    let mut hovered = None;
    let label = label.to_string();
    egui::ScrollArea::both().id_salt(("pair-table", &label)).auto_shrink([false, false]).show_viewport(ui, |ui, viewport| {
        let (rect, response) = ui.allocate_exact_size(total, Sense::hover());
        let name = format!("{label} table");
        response.widget_info(move || egui::WidgetInfo::labeled(egui::Role::Table, true, &name));
        let response = response;
        let painter = ui.painter_at(rect.intersect(ui.clip_rect()));
        let origin = rect.min;
        let first_row = ((viewport.min.y / row_h).floor() as usize).saturating_sub(1);
        let last_row = ((viewport.max.y / row_h).ceil() as usize).min(rows);
        let first_col = (((viewport.min.x - head_w) / cell_w).floor().max(0.0) as usize).min(cols);
        let last_col = (((viewport.max.x - head_w) / cell_w).ceil().max(0.0) as usize + 1).min(cols);
        painter.rect_filled(Rect::from_min_size(origin, Vec2::new(total.x, row_h)), 0.0, visuals.faint_bg_color);
        painter.rect_filled(Rect::from_min_size(origin, Vec2::new(head_w, total.y)), 0.0, visuals.faint_bg_color);
        for c in first_col..last_col {
            let x = origin.x + head_w + (c as f32 + 1.0) * cell_w - char_w * 0.75;
            painter.text(
                Pos2::new(x, origin.y + 2.0),
                Align2::RIGHT_TOP,
                fmt_axis(x_vals.get(c).copied().unwrap_or(f64::NAN)),
                font.clone(),
                visuals.weak_text_color(),
            );
        }
        for r in first_row..last_row {
            let y = origin.y + (r as f32 + 1.0) * row_h;
            painter.text(
                Pos2::new(origin.x + head_w - char_w * 0.75, y + 2.0),
                Align2::RIGHT_TOP,
                fmt_axis(y_vals.get(r).copied().unwrap_or(f64::NAN)),
                font.clone(),
                visuals.weak_text_color(),
            );
            for c in first_col..last_col {
                let cell = Rect::from_min_size(Pos2::new(origin.x + head_w + c as f32 * cell_w, y), Vec2::new(cell_w, row_h));
                if let Some(f) = fills.get(r * cols + c).filter(|f| **f != Color32::TRANSPARENT) {
                    painter.rect_filled(cell.shrink(0.5), 0.0, *f);
                }
                if (r, c) == cursor {
                    painter.rect_stroke(cell.shrink(0.5), 0.0, Stroke::new(1.0, visuals.weak_text_color()), StrokeKind::Inside);
                }
                let Some(raw) = map.raw_at(img, r, c) else { continue };
                painter.text(
                    Pos2::new(cell.right() - char_w * 0.75, cell.top() + 2.0),
                    Align2::RIGHT_TOP,
                    map.format_value(raw),
                    font.clone(),
                    visuals.text_color(),
                );
            }
        }
        if let Some(p) = response.hover_pos() {
            let (x, y) = (p.x - origin.x - head_w, p.y - origin.y - row_h);
            if x >= 0.0 && y >= 0.0 {
                let (r, c) = ((y / row_h) as usize, (x / cell_w) as usize);
                if r < rows && c < cols {
                    hovered = Some(r * cols + c);
                    response.clone().on_hover_text_at_pointer(tip(r * cols + c));
                }
            }
        }
    });
    hovered
}

/// What the colours mean.
fn legend(ui: &mut egui::Ui, higher: Color32, lower: Color32) {
    ui.horizontal_wrapped(|ui| {
        for (c, t) in [(higher, "higher than the other side"), (lower, "lower than the other side")] {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(12.0, 12.0), Sense::hover());
            ui.painter().rect_filled(rect, 2.0, c);
            ui.weak(t);
        }
    });
}

/// The higher/lower colour of a difference, stronger for a larger one.
fn shade_colour(s: compare::Shade, higher: Color32, lower: Color32) -> Color32 {
    let base = match s.direction {
        Direction::Same => return Color32::TRANSPARENT,
        Direction::Higher => higher,
        Direction::Lower => lower,
    };
    let alpha = (70.0 + 185.0 * s.strength.clamp(0.0, 1.0)) as u8;
    Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha)
}

fn sort_arrow(ui: &mut egui::Ui, descending: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(9.0, 9.0), Sense::hover());
    let c = rect.center();
    let (tip, base) = if descending { (rect.bottom(), rect.top() + 1.0) } else { (rect.top(), rect.bottom() - 1.0) };
    let points = vec![egui::pos2(c.x, tip), egui::pos2(rect.left(), base), egui::pos2(rect.right(), base)];
    ui.painter().add(egui::Shape::convex_polygon(points, ui.visuals().strong_text_color(), Stroke::NONE));
}

fn fmt_num(v: f64) -> String {
    if v.abs() >= 1000.0 || v.fract() == 0.0 {
        format!("{v:.0}")
    } else if v.abs() >= 10.0 {
        format!("{v:.2}")
    } else {
        format!("{v:.3}")
    }
}

fn fmt_signed(v: f64) -> String {
    if v > 0.0 { format!("+{}", fmt_num(v)) } else { fmt_num(v) }
}

fn offset_text(o: i64) -> String {
    if o < 0 { format!("-{:X}", o.unsigned_abs()) } else { format!("{o:X}") }
}

/// A signed hex offset, with or without "0x" and "h".
fn parse_offset(t: &str) -> Option<i64> {
    let t = t.trim();
    let (neg, t) = match t.strip_prefix('-') {
        Some(rest) => (true, rest.trim()),
        None => (false, t.strip_prefix('+').unwrap_or(t).trim()),
    };
    let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
    let t = t.strip_suffix('h').or_else(|| t.strip_suffix('H')).unwrap_or(t);
    let v = i64::from_str_radix(t, 16).ok()?;
    // A second sign makes `v` negative, and the lowest value has no positive.
    if neg { v.checked_neg() } else { Some(v) }
}

#[cfg(test)]
mod tests;
