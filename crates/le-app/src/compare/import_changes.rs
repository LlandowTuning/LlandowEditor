//! Import changes (SPEC3 CMP-5…CMP-7).
//!
//! The typical job: a Stage 1 tune on one ECU (side A, the donor, against its
//! own Original) is carried over to a slightly different ECU's stock file
//! (side B, the recipient), where the maps sit at an offset. The maps view of
//! the comparison ticks the maps and sends them here.
//!
//! For each map the assistant shows where it goes in B, what will be written
//! (A's values, or A's change applied to B as a difference or a ratio, per
//! `le_core::transfer`), and the conflicts: B already changed against its own
//! reference, the structure differs, or the map would write over checksum
//! storage or another excluded range. Each map can be skipped. A preview lists
//! B's bytes before and after.
//!
//! Applying hands one [`Proposal`] to the workspace, which commits it on B's
//! hex view: one undo step, written to B's project. A read-only B refuses it,
//! with the "Unlock for editing" route of the workspace. Afterwards a report of
//! what was written and skipped can be saved into B's project as a linked file.

mod stock;
use std::ops::Range;
use std::sync::Arc;

use eframe::egui::{self, RichText};
use le_core::Image;
use le_core::compare;
use le_core::edit::Proposal;
use le_core::maps::{AxisDir, MapDef};
use le_core::project::fsio::{now_utc, sha256_hex};
use le_core::transfer::{self, AxisMatch, AxisPolicy, MapTransfer, Mode, Options, PlanItem, SkipReason, TransferPlan};
use le_ui::dialog;

use crate::compare::maps::{SideInput, Sides, TickedMap};
use crate::compare::protection::{self, Storage};

/// Rows of the byte preview and of a map's cells shown before "and n more".
const PREVIEW_ROWS: usize = 400;
const CELL_ROWS: usize = 200;
/// Said when the plan on screen was replaced before Apply could write it.
pub(super) const REBUILT: &str = "The preview was worked out again before it was applied. Nothing was written. Review it and apply again.";
const IMPORTED: &str = "Imported. You can save the report in B's project.";

/// One input file of the import, shown by name and hash (CMP-5).
#[derive(Clone, Debug)]
pub struct Input {
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
}

/// Bytes of B that are never written: checksum storage and the like (CMP-7).
#[derive(Clone, Debug, PartialEq)]
pub struct Excluded {
    pub range: Range<usize>,
    pub why: String,
}

/// What the assistant works from. The workspace gives it every frame; the
/// plan is worked out again only when something in it changed.
#[derive(Clone, Debug)]
pub struct Inputs {
    pub donor_original: Input,
    pub donor: Input,
    pub recipient_original: Input,
    pub recipient: Input,
    /// Every map of B's enabled packs, for the shared-axis checks.
    pub recipient_maps: Arc<Vec<MapDef>>,
    /// Byte `a` of A is byte `a + offset` of B (for the report).
    pub offset: i64,
    pub excluded: Vec<Excluded>,
    /// Actual configured storage in donor and recipient coordinates. A read
    /// error must block a transfer even when the map names look harmless.
    pub(super) storage: Result<Storage, String>,
    /// B cannot be written to now.
    pub read_only: bool,
}

impl Inputs {
    /// The four files from the compare sides: A against its own reference,
    /// B against its own. A side with no reference of its own (none, or the
    /// other side) counts as its own original.
    pub fn from_sides(sides: &Sides, offset: i64, excluded: Vec<Excluded>) -> Inputs {
        let original = |s: &SideInput| match &s.reference {
            Some(r) if !s.reference_is_other_side && r.len() == s.bytes.len() => {
                Input { name: format!("{} · {}", project_of(&s.title), s.reference_name), bytes: r.clone() }
            }
            _ => Input { name: format!("{} (no reference of its own: its current bytes)", s.title), bytes: s.bytes.clone() },
        };
        Inputs {
            donor_original: original(&sides.a),
            donor: Input { name: sides.a.title.clone(), bytes: sides.a.bytes.clone() },
            recipient_original: original(&sides.b),
            recipient: Input { name: sides.b.title.clone(), bytes: sides.b.bytes.clone() },
            recipient_maps: sides.b.maps.clone(),
            offset,
            excluded,
            storage: Ok(Storage::default()),
            read_only: sides.b.read_only,
        }
    }

    /// Tools discards the selection if the alignment or map pairing changes.
    /// For that selection, compare the actual excluded ranges, which can
    /// move without changing their count.
    fn same_plan_inputs(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.donor_original.bytes, &other.donor_original.bytes)
            && Arc::ptr_eq(&self.donor.bytes, &other.donor.bytes)
            && Arc::ptr_eq(&self.recipient_original.bytes, &other.recipient_original.bytes)
            && Arc::ptr_eq(&self.recipient.bytes, &other.recipient.bytes)
            && Arc::ptr_eq(&self.recipient_maps, &other.recipient_maps)
            && self.excluded == other.excluded
            && self.storage == other.storage
            && self.read_only == other.read_only
    }
}

/// "project" of "project · version".
fn project_of(title: &str) -> &str {
    title.split(" · ").next().unwrap_or(title)
}

/// Words that mark a map as checksum storage.
const CHECKSUM_WORDS: [&str; 4] = ["checksum", "chksum", "prüfsumme", "crc"];

/// Checksum storage known by name: maps of B, and maps of A placed in B at
/// the offset, whose name, symbol, folder or description says checksum or CRC.
/// LlandowEditor has no checksum definitions yet; this is what the map lists tell.
pub fn checksum_ranges(a_maps: &[MapDef], b_maps: &[MapDef], offset: i64, b_len: usize) -> Vec<Excluded> {
    let is_sum = |m: &MapDef| {
        [&m.name, &m.symbol, &m.folder, &m.description].iter().any(|t| {
            let t = t.to_lowercase();
            CHECKSUM_WORDS.iter().any(|w| t.contains(w))
        })
    };
    let span = |m: &MapDef| {
        let mut s = m.extent();
        for r in m.axis_ranges(AxisDir::X).into_iter().chain(m.axis_ranges(AxisDir::Y)) {
            s = s.start.min(r.start)..s.end.max(r.end);
        }
        s
    };
    let mut out = Vec::new();
    for m in b_maps.iter().filter(|m| is_sum(m)) {
        out.push(Excluded { range: span(m), why: format!("checksum storage ({} in B's map list)", m.name) });
    }
    for m in a_maps.iter().filter(|m| is_sum(m)) {
        if let Some(moved) = compare::moved(m, offset) {
            let r = span(&moved);
            if r.start < b_len && !out.iter().any(|e: &Excluded| e.range == r) {
                out.push(Excluded { range: r, why: format!("checksum storage ({} of A's map list, at the offset)", m.name) });
            }
        }
    }
    out
}

/// One ticked map and the choices for it.
#[derive(Clone, Debug)]
pub struct Item {
    pub map: TickedMap,
    stock: Option<Result<Arc<MapDef>, String>>,
    pub mode: Mode,
    pub axes: AxisPolicy,
    /// Consent applies to this pair of maps only.
    units_reviewed: bool,
    /// Left out of the import.
    pub skip: bool,
    /// The user ticked or unticked Skip: the default no longer applies.
    skip_chosen: bool,
}

/// Something about a map the user should know before importing it.
#[derive(Clone, Debug, PartialEq)]
pub enum Conflict {
    /// B's map already differs from B's own reference in this many cells:
    /// importing writes over a change made in B.
    RecipientChanged(usize),
    /// The map's structure in B is not A's (size, storage or axes).
    StructureDiffers(String),
    /// The map would write bytes that are never to be written.
    Excluded { why: String, bytes: Range<usize> },
    /// The map cannot be carried over at all.
    Cannot(String),
    /// B's map was placed by its axes alone (`How::ByAxis`): B's stock
    /// values differ from A's reference in this many cells, if known. Check
    /// the place before importing.
    FoundByAxis(Option<usize>),
}

impl Conflict {
    pub fn text(&self) -> String {
        match self {
            Conflict::RecipientChanged(n) => {
                format!("B already differs from its reference in {n} cell{} of this map", if *n == 1 { "" } else { "s" })
            }
            Conflict::StructureDiffers(s) => format!("structure differs: {s}"),
            Conflict::Excluded { why, bytes } => {
                format!("writes {:X}h–{:X}h of B, which is {why}", bytes.start, bytes.end.saturating_sub(1))
            }
            Conflict::Cannot(s) => format!("cannot be imported: {s}"),
            Conflict::FoundByAxis(Some(n)) => format!(
                "found by its axes only: B's stock values differ from A's reference in {n} cell{}; check the place",
                if *n == 1 { "" } else { "s" }
            ),
            Conflict::FoundByAxis(None) => "found by its axes only; check the place".to_string(),
        }
    }
}

/// What the assistant worked out for one map.
#[derive(Clone, Debug)]
pub struct Check {
    /// The map as it lies in B.
    pub b_map: Option<MapDef>,
    pub axis: Option<AxisMatch>,
    pub units: Option<transfer::UnitReview>,
    pub transfer: Result<MapTransfer, SkipReason>,
    /// Cells where B's reference differs from A's reference: the two stock files differ.
    pub stock_differs: Option<usize>,
    pub conflicts: Vec<Conflict>,
}

impl Check {
    /// The map can be carried over (if not skipped).
    pub fn possible(&self) -> bool {
        self.transfer.is_ok() && !self.conflicts.iter().any(|c| matches!(c, Conflict::Cannot(_)))
    }
}

/// The plan for the current inputs and choices.
pub struct Built {
    /// Which plan this is: another number each time one is worked out.
    number: u64,
    choices: u64,
    pub checks: Vec<Check>,
    /// The maps not skipped, carried over together.
    pub plan: TransferPlan,
    /// For each item of the plan, the index of its map in [`ImportChanges::items`].
    pub plan_items: Vec<usize>,
    /// SHA-256 of the four inputs, in the order donor original, donor, recipient original, recipient.
    pub hashes: [String; 4],
}

impl Built {
    fn skip_reason(&self, items: &[Item], reason: &SkipReason) -> String {
        let SkipReason::Overlap { with, bytes } = reason else { return reason.to_string() };
        // Plan indices omit manually skipped and incompatible rows.
        let other = &items[self.plan_items[*with]].map.a_map.name;
        let at = if bytes.len() == 1 {
            format!("{:X}h", bytes.start)
        } else {
            format!("{:X}h–{:X}h", bytes.start, bytes.end.saturating_sub(1))
        };
        format!("overlaps “{other}” at B {at}. Both maps were skipped.")
    }
}

/// What the workspace must do after a frame.
#[derive(Clone, Debug)]
pub enum Effect {
    /// Commit this on B as one undo step, then call [`ImportChanges::applied`]
    /// (or [`ImportChanges::refuse`]). Only while [`ImportChanges::is_current`]
    /// for `plan`: the bytes must be those of the preview that was accepted.
    Apply { proposal: Proposal, plan: u64 },
    /// "Unlock for editing": reopen B's project as the writer.
    Unlock,
    /// Save the report into B's project, then call [`ImportChanges::saved`].
    SaveReport { file_name: String, text: String },
}

/// The report of one import.
#[derive(Clone, Debug)]
pub struct Report {
    pub file_name: String,
    pub text: String,
    /// Where it was saved, once it was.
    pub saved: Option<String>,
}

/// The Import changes assistant.
pub struct ImportChanges {
    pub open: bool,
    pub items: Vec<Item>,
    /// The mode "Set all" gives, and the mode of maps sent later.
    pub default_mode: Mode,
    inputs: Option<Inputs>,
    stock: Option<stock::Baseline>,
    own_original: Option<Input>,
    choices: u64,
    built: Option<Built>,
    /// Plans worked out so far.
    plans: u64,
    /// The plan the window last showed, and the one it showed when the mouse
    /// went down on Apply: a click accepts that one and no other.
    shown: Option<u64>,
    pressed: Option<u64>,
    /// Why the last Apply or Save was refused.
    pub refused: Option<String>,
    /// The workspace can unlock B (another project opened for reading).
    pub can_unlock: bool,
    pub note: Option<String>,
    pub report: Option<Report>,
    /// The report of an import that waits for the checksum coverage review.
    waiting: Option<Report>,
    hash_cache: Vec<(Arc<Vec<u8>>, String)>,
    effects: Vec<Effect>,
}

impl Default for ImportChanges {
    fn default() -> Self {
        ImportChanges {
            open: false,
            items: Vec::new(),
            default_mode: Mode::Difference,
            inputs: None,
            stock: None,
            own_original: None,
            choices: 0,
            built: None,
            plans: 0,
            shown: None,
            pressed: None,
            refused: None,
            can_unlock: false,
            note: None,
            report: None,
            waiting: None,
            hash_cache: Vec::new(),
            effects: Vec::new(),
        }
    }
}

impl ImportChanges {
    /// A pending plan owns copies of its definitions. Discard those choices
    /// when either pack changes, but leave completed reports available.
    pub(super) fn invalidate_maps(&mut self) {
        self.effects.clear();
        self.stock = None;
        self.own_original = None;
        self.items.clear();
        self.built = None;
        self.inputs = None;
        if self.open && self.report.is_none() {
            self.refuse("The comparison changed. Select the maps again in Compare maps.".into());
        }
    }

    /// The maps ticked in the maps view: the assistant opens with them. Maps
    /// already there keep their choices.
    pub fn start(&mut self, maps: Vec<TickedMap>) {
        self.replace_stock(None);
        let old = std::mem::take(&mut self.items);
        self.items = maps
            .into_iter()
            .map(|m| match old.iter().find(|o| o.map.a == m.a && o.map.a_map == m.a_map) {
                Some(o) => Item { map: m, units_reviewed: false, ..o.clone() },
                None => Item {
                    map: m,
                    stock: None,
                    mode: self.default_mode,
                    axes: AxisPolicy::Refuse,
                    units_reviewed: false,
                    skip: false,
                    skip_chosen: false,
                },
            })
            .collect();
        self.open = true;
        self.refused = None;
        self.report = None;
        self.waiting = None;
        self.note = None;
        self.choices += 1;
    }

    /// The inputs as they are now. The plan is worked out again when they changed.
    pub fn set_inputs(&mut self, mut inputs: Inputs) {
        self.own_original = Some(inputs.donor_original.clone());
        if let Some(stock) = &self.stock {
            inputs.donor_original = stock.input.clone();
        }
        if self.inputs.as_ref().is_none_or(|i| !i.same_plan_inputs(&inputs)) {
            self.built = None;
        }
        if self.inputs.as_ref().is_some_and(|i| i.read_only) && !inputs.read_only {
            // B was unlocked (here or on the connect bar): the refusal no longer holds.
            self.refused = None;
            self.note = Some("B is unlocked: its working copy is shown, and the preview is worked out again for it.".into());
        }
        self.inputs = Some(inputs);
    }

    /// Set a map's mode (by index into [`ImportChanges::items`]).
    pub fn set_mode(&mut self, i: usize, mode: Mode) {
        if let Some(it) = self.items.get_mut(i) {
            it.mode = mode;
            self.choices += 1;
        }
    }

    /// Every map's mode.
    pub fn set_all_modes(&mut self, mode: Mode) {
        self.default_mode = mode;
        for it in &mut self.items {
            it.mode = mode;
        }
        self.choices += 1;
    }

    pub fn set_axes(&mut self, i: usize, axes: AxisPolicy) {
        if let Some(it) = self.items.get_mut(i) {
            it.axes = axes;
            self.choices += 1;
        }
    }

    pub fn review_units(&mut self, i: usize, reviewed: bool) {
        if let Some(it) = self.items.get_mut(i) {
            it.units_reviewed = reviewed;
            self.choices += 1;
        }
    }

    pub fn set_skip(&mut self, i: usize, skip: bool) {
        if let Some(it) = self.items.get_mut(i) {
            it.skip = skip;
            it.skip_chosen = true;
            self.choices += 1;
        }
    }

    /// The plan for the current inputs and choices, worked out if needed.
    pub fn built(&mut self) -> Option<&Built> {
        let inputs = self.inputs.as_ref()?;
        if self.built.as_ref().is_none_or(|b| b.choices != self.choices) {
            let hashes = [&inputs.donor_original, &inputs.donor, &inputs.recipient_original, &inputs.recipient]
                .map(|i| hash_cached(&mut self.hash_cache, &i.bytes));
            let (checks, plan, plan_items) = build(&mut self.items, inputs);
            self.plans += 1;
            self.built = Some(Built { number: self.plans, choices: self.choices, checks, plan, plan_items, hashes });
        }
        self.built.as_ref()
    }

    /// Is this still the plan for the current inputs and choices?
    pub fn is_current(&self, plan: u64) -> bool {
        self.built.as_ref().is_some_and(|b| b.number == plan && b.choices == self.choices)
    }

    /// A click on "Apply to B", for the plan that was on screen at the time.
    fn accept(&mut self, seen: Option<u64>) {
        if seen.is_some_and(|plan| self.is_current(plan)) {
            self.apply();
        } else {
            self.refuse(REBUILT.into());
        }
    }

    /// "Apply to B": the combined proposal goes to the workspace.
    pub fn apply(&mut self) {
        if let Some(stock) = &self.stock
            && let Err(reason) = stock.recheck()
        {
            self.refuse(reason);
            return;
        }
        let read_only = self.inputs.as_ref().is_none_or(|i| i.read_only);
        let Some(b) = self.built() else { return };
        if b.plan.proposal.is_empty() {
            self.note = Some("Nothing to write: every map is skipped, or B already holds the values.".into());
            return;
        }
        let proposal = self.labelled_proposal();
        if read_only {
            self.refuse(
                "Side B is read-only, so nothing can be imported into it. Open that project in its own window to change it.".into(),
            );
            return;
        }
        if let (Some(proposal), Some(plan)) = (proposal, self.built.as_ref().map(|b| b.number)) {
            self.refused = None;
            self.effects.push(Effect::Apply { proposal, plan });
        }
    }

    /// The plan's proposal, labelled with the donor and the modes (CMP-7).
    fn labelled_proposal(&self) -> Option<Proposal> {
        let b = self.built.as_ref()?;
        let inputs = self.inputs.as_ref()?;
        let mut modes: Vec<&str> = b.plan_items.iter().filter_map(|&i| self.items.get(i)).map(|it| it.mode.label()).collect();
        modes.sort();
        modes.dedup();
        let n = b.plan.planned.len();
        let mut p = b.plan.proposal.clone();
        p.label = format!("import changes from {}: {n} map{} ({})", inputs.donor.name, if n == 1 { "" } else { "s" }, modes.join(", "));
        Some(p)
    }

    /// The workspace refused the import or the save.
    pub fn refuse(&mut self, why: String) {
        self.refused = Some(why);
    }

    /// The workspace committed the import; `after` is B's bytes now.
    pub fn applied(&mut self, after: &[u8]) {
        self.refused = None;
        let text = self.report_text(&sha256_hex(after));
        let stamp: String = now_utc().chars().filter(|c| c.is_ascii_digit()).take(14).collect();
        let file_name = format!("Import changes {stamp}.txt");
        self.note = Some(IMPORTED.into());
        self.report = Some(Report { file_name, text, saved: None });
    }

    /// The import waits for the checksum coverage review in B's window. `after`
    /// is what B will hold: the report is made now, from the plan as applied.
    pub fn hold(&mut self, after: &[u8], why: String) {
        self.applied(after);
        self.waiting = self.report.take();
        self.note = Some(why);
    }

    /// The review of a waiting import is over: it was written, or why not. Says
    /// nothing once other maps were sent here: the preview is not that import's.
    pub fn answered(&mut self, answer: Result<String, String>) {
        let Some(report) = self.waiting.take() else { return };
        match answer {
            Ok(_) => {
                self.refused = None;
                self.note = Some(IMPORTED.into());
                self.report = Some(report);
            }
            Err(why) => {
                self.note = None;
                self.refuse(why);
            }
        }
    }

    /// The workspace saved the report (the linked file's path in B's project), or could not.
    pub fn saved(&mut self, result: Result<String, String>) {
        match result {
            Ok(path) => {
                self.refused = None;
                self.note = Some(format!("Report saved in B's project as {path}"));
                if let Some(r) = &mut self.report {
                    r.saved = Some(path);
                }
            }
            Err(e) => self.refused = Some(e),
        }
    }

    /// The report of what the current plan writes and skips.
    fn report_text(&mut self, after_hash: &str) -> String {
        let items = self.items.clone();
        let Some(inputs) = self.inputs.clone() else { return String::new() };
        let Some(b) = self.built() else { return String::new() };
        let mut t = String::new();
        t.push_str("LlandowEditor: Import changes report\n");
        t.push_str(&format!("Date (UTC): {}\n\n", now_utc()));
        for (label, input, hash) in [
            ("Donor original", &inputs.donor_original, &b.hashes[0]),
            ("Donor version", &inputs.donor, &b.hashes[1]),
            ("Recipient original", &inputs.recipient_original, &b.hashes[2]),
            ("Recipient before import", &inputs.recipient, &b.hashes[3]),
        ] {
            t.push_str(&format!("{label}: {}\n  {} bytes, SHA-256 {hash}\n", input.name, input.bytes.len()));
        }
        for it in &items {
            if let Some(s) = &it.stock {
                let description = match s {
                    Ok(m) => format!("{} at {:X}h, {} · {}", m.name, m.address, m.map_id, it.axes.label()),
                    Err(reason) => reason.clone(),
                };
                t.push_str(&format!("Independent stock for {} · {description}\n", it.map.a_map.name));
            }
        }
        t.push_str(&format!("Recipient after import: SHA-256 {after_hash}\n"));
        t.push_str(&format!("Offset of B against A: {}\n", fmt_offset(inputs.offset)));
        t.push_str(&format!("Summary: {}\n\n", b.plan.summary()));
        t.push_str(&format!("Written ({}):\n", b.plan.planned.len()));
        for p in &b.plan.planned {
            let it = &items[b.plan_items[p.index]];
            let first = p.ranges.first().map_or(0, |r| r.start);
            let last = p.ranges.last().map_or(0, |r| r.end.saturating_sub(1));
            t.push_str(&format!(
                "- {} -> B {:X}h ({}), {} mode, {} cell{} changed{}, bytes {first:X}h-{last:X}h\n",
                p.donor_name,
                it.map.b_map.as_ref().map_or(0, |m| m.address),
                p.recipient_name,
                it.mode.label(),
                p.transfer.proposal.cells,
                if p.transfer.proposal.cells == 1 { "" } else { "s" },
                if p.transfer.proposal.clamped > 0 { format!(", {} clamped", p.transfer.proposal.clamped) } else { String::new() },
            ));
            for w in &p.transfer.warnings {
                t.push_str(&format!("    note: {w}\n"));
            }
            for s in &p.shared_axes {
                t.push_str(&format!("    its {} axis is shared with {} (not written)\n", s.dir.label(), s.with.join(", ")));
            }
            for c in &b.checks[b.plan_items[p.index]].conflicts {
                t.push_str(&format!("    conflict: {}\n", c.text()));
            }
        }
        let mut skipped: Vec<String> = Vec::new();
        for (i, it) in items.iter().enumerate() {
            let c = &b.checks[i];
            if let Some(Conflict::Cannot(reason)) = c.conflicts.iter().find(|c| matches!(c, Conflict::Cannot(_))) {
                skipped.push(format!("- {}: {}", it.map.a_map.name, reason));
            } else if it.skip {
                let why: Vec<String> = c.conflicts.iter().map(Conflict::text).collect();
                skipped.push(format!(
                    "- {}: skipped by the user{}",
                    it.map.a_map.name,
                    if why.is_empty() { String::new() } else { format!(" ({})", why.join("; ")) }
                ));
            } else if let Err(e) = &c.transfer {
                skipped.push(format!("- {}: {e}", it.map.a_map.name));
            }
        }
        for s in &b.plan.skipped {
            skipped.push(format!("- {}: {}", s.donor_name, b.skip_reason(&items, &s.reason)));
        }
        t.push_str(&format!("\nSkipped ({}):\n", skipped.len()));
        for s in skipped {
            t.push_str(&s);
            t.push('\n');
        }
        t.push_str("\nChecksums were not corrected during the transfer. Verify the resulting image before export.\n");
        t
    }

    /// The window. Returns what the workspace must do.
    pub fn show(&mut self, ctx: &egui::Context) -> Vec<Effect> {
        if self.open {
            let mut open = true;
            dialog::window(ctx, "Import changes")
                .id(egui::Id::unique("import-changes"))
                .open(&mut open)
                .default_size([1050.0, 680.0])
                .show(ctx, |ui| self.ui(ui));
            self.open = open;
        }
        std::mem::take(&mut self.effects)
    }

    fn preview(&mut self) -> Option<(&Inputs, &[Item], &Built)> {
        self.built()?;
        Some((self.inputs.as_ref()?, &self.items, self.built.as_ref()?))
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        // Long map lists, expanded cells and the report scroll together. Keep the
        // decision and its current cell count visible when the window is resized.
        let status = self.refused.is_some() || self.note.is_some();
        let reserve = if status { 110. } else { 68. };
        let height = (ui.available_height() - reserve).max(96.);
        egui::ScrollArea::vertical().id_salt("import-review").max_height(height).auto_shrink([false, true]).show(ui, |ui| self.review(ui));
        if status {
            self.status(ui);
        }
        let Some(plan) = &self.built else { return };
        let number = plan.number;
        let button = apply_button(ui, plan);
        // The plan can be worked out again between two frames, and even while
        // the mouse is down. What was read is what was there before that.
        if button.is_pointer_button_down_on() {
            self.pressed = self.pressed.or(self.shown);
        }
        if button.clicked() {
            let seen = self.pressed.or(self.shown);
            self.accept(seen);
        }
        if !button.is_pointer_button_down_on() {
            self.pressed = None;
        }
        self.shown = Some(number);
    }

    fn review(&mut self, ui: &mut egui::Ui) {
        if self.report.is_none() && !self.items.is_empty() {
            self.stock_ui(ui);
        }
        let Some((inputs, items, plan)) = self.preview() else {
            ui.label("Waiting for the comparison…");
            return;
        };
        input_summary(ui, inputs, plan);
        for choice in map_choices(ui, items, plan) {
            match choice {
                Choice::All(mode) => self.set_all_modes(mode),
                Choice::Mode(i, mode) => self.set_mode(i, mode),
                Choice::Axes(i, policy) => self.set_axes(i, policy),
                Choice::ReviewUnits(i, reviewed) => self.review_units(i, reviewed),
                Choice::Skip(i, skip) => self.set_skip(i, skip),
            }
        }

        // The cells, byte preview and Apply button must all describe this
        // frame's choices. Rebuild once, after the map controls have finished.
        let Some((_, items, plan)) = self.preview() else { return };
        cell_preview(ui, items, plan);
        byte_preview(ui, plan);
        if let Some(report) = &self.report
            && let Some(save) = report_ui(ui, report)
        {
            self.effects.push(save);
        }
    }

    fn status(&mut self, ui: &mut egui::Ui) {
        let warn = ui.visuals().warn_fg_color;
        ui.horizontal_wrapped(|ui| {
            if let Some(why) = &self.refused {
                if self.can_unlock
                    && ui.button("Unlock for editing").on_hover_text("Open side B's project for writing, if no one else is").clicked()
                {
                    self.effects.push(Effect::Unlock);
                }
                ui.colored_label(warn, why);
            } else if let Some(n) = &self.note {
                ui.label(n);
            }
        });
    }
}

fn input_summary(ui: &mut egui::Ui, inputs: &Inputs, b: &Built) {
    let warn = ui.visuals().warn_fg_color;
    egui::Grid::new("import-inputs").num_columns(3).spacing([18., 4.]).show(ui, |ui| {
        for (label, input, hash) in [
            ("Donor original", &inputs.donor_original, &b.hashes[0]),
            ("Donor version", &inputs.donor, &b.hashes[1]),
            ("Recipient original", &inputs.recipient_original, &b.hashes[2]),
            ("Recipient (B now)", &inputs.recipient, &b.hashes[3]),
        ] {
            dialog::heading(ui, label);
            ui.label(&input.name);
            ui.monospace(format!("SHA-256 {}…", &hash[..16.min(hash.len())])).on_hover_text(hash.as_str());
            ui.end_row();
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.monospace(format!("Offset of B: {}", fmt_offset(inputs.offset)));
        if inputs.read_only {
            ui.colored_label(warn, "B is read-only: open that project in its own window to apply.");
        }
    });
}

enum Choice {
    All(Mode),
    Mode(usize, Mode),
    Axes(usize, AxisPolicy),
    ReviewUnits(usize, bool),
    Skip(usize, bool),
}

fn map_choices(ui: &mut egui::Ui, items: &[Item], b: &Built) -> Vec<Choice> {
    let mut choices = Vec::new();
    let ratio_refusal = b.checks.iter().filter_map(|c| c.units.as_ref()).find_map(|u| u.ratio_refusal.as_deref());
    ui.horizontal_wrapped(|ui| {
        ui.label("Set every map to");
        for m in [Mode::Absolute, Mode::Difference, Mode::Percent] {
            let name = format!("All: {}", mode_name(m));
            let allowed = m != Mode::Percent || ratio_refusal.is_none();
            let resp = ui
                .add_enabled(allowed, egui::Button::new(mode_name(m)))
                .on_hover_text(mode_tip(m))
                .on_disabled_hover_text(ratio_refusal.unwrap_or_default());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, allowed, &name));
            if resp.clicked() {
                choices.push(Choice::All(m));
            }
        }
    });
    ui.separator();
    egui::ScrollArea::both().id_salt("import-maps").max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
        egui::Grid::new("import-items").striped(true).num_columns(6).spacing([18., 6.]).show(ui, |ui| {
            for h in ["Skip", "Map (A)", "Goes to in B", "Mode", "Writes", "Conflicts"] {
                dialog::heading(ui, h);
            }
            ui.end_row();
            for i in 0..items.len() {
                map_choice_row(ui, i, items, b, &mut choices);
            }
        });
    });
    choices
}

fn map_choice_row(ui: &mut egui::Ui, i: usize, items: &[Item], b: &Built, changes: &mut Vec<Choice>) {
    let it = &items[i];
    let c = &b.checks[i];
    let m = &it.map.a_map;
    let mut skip = it.skip || !c.possible();
    let name = format!("Skip {}", m.name);
    let resp = ui.add_enabled(c.possible(), egui::Checkbox::new(&mut skip, ""));
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, c.possible(), skip, &name));
    if resp.changed() {
        changes.push(Choice::Skip(i, skip));
    }
    ui.vertical(|ui| {
        ui.label(RichText::new(&m.name).strong());
        let sub = [m.symbol.as_str(), m.folder.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ");
        if !sub.is_empty() {
            ui.weak(sub);
        }
    })
    .response
    .on_hover_text(format!("A {:X}h, {}×{}", m.address, m.columns, m.rows));
    ui.label(destination(it, c));
    ui.vertical(|ui| {
        ui.horizontal(|ui| mode_and_axes(ui, i, it, c, changes));
        if let Some(review) = &c.units {
            if !review.unlabelled.is_empty() {
                let note = format!("{} unlabelled on both maps", review.unlabelled.join(", "));
                if it.axes == AxisPolicy::Interpolate {
                    ui.colored_label(ui.visuals().warn_fg_color, note)
                        .on_hover_text("Check both maps use the same scale before interpolating.");
                } else {
                    ui.weak(note);
                }
            }
            for change in review.conversions.iter().chain(&review.unknown) {
                ui.weak(change);
            }
            if review.needs_review() {
                let label = if review.discrete() {
                    "I verified state codes and units"
                } else if review.unknown.is_empty() && review.unlabelled.is_empty() {
                    "Convert to B’s units"
                } else if review.conversions.is_empty() {
                    "I verified the units"
                } else {
                    "Convert and accept unverified units"
                };
                let mut reviewed = it.units_reviewed;
                if ui.checkbox(&mut reviewed, label).changed() {
                    changes.push(Choice::ReviewUnits(i, reviewed));
                }
            }
        }
    });
    let skipped = b.plan.skipped.iter().find(|s| b.plan_items.get(s.index) == Some(&i));
    if skip || skipped.is_some() {
        ui.weak("Skipped");
    } else {
        ui.label(writes_text(c));
    }
    ui.vertical(|ui| conflicts(ui, c, skipped.map(|s| b.skip_reason(items, &s.reason))));
    ui.end_row();
}

fn mode_and_axes(ui: &mut egui::Ui, i: usize, it: &Item, c: &Check, changes: &mut Vec<Choice>) {
    let m = &it.map.a_map;
    let combo_name = format!("Mode for {}", m.name);
    let combo = egui::ComboBox::from_id_salt(("import-mode", i)).selected_text(mode_name(it.mode)).width(110.0).show_ui(ui, |ui| {
        for mode in [Mode::Absolute, Mode::Difference, Mode::Percent] {
            let refusal = c.units.as_ref().and_then(|u| u.ratio_refusal.as_deref()).filter(|_| mode == Mode::Percent);
            let button = egui::Button::selectable(it.mode == mode, mode_name(mode));
            let response = ui.add_enabled(refusal.is_none(), button).on_hover_text(mode_tip(mode));
            if response.on_disabled_hover_text(refusal.unwrap_or_default()).clicked() {
                changes.push(Choice::Mode(i, mode));
            }
        }
    });
    combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &combo_name));
    if let Some(choices) = axis_choices(c.axis.as_ref()) {
        let axes_name = format!("Axes for {}", m.name);
        let combo = egui::ComboBox::from_id_salt(("import-axes", i))
            .selected_text(format!("axes: {}", it.axes.label()))
            .width(130.0)
            .show_ui(ui, |ui| {
                for p in choices {
                    if ui.selectable_label(it.axes == p, p.label()).clicked() {
                        changes.push(Choice::Axes(i, p));
                    }
                }
            });
        combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &axes_name));
    }
}

fn conflicts(ui: &mut egui::Ui, c: &Check, skipped: Option<String>) {
    let warn = ui.visuals().warn_fg_color;
    let err = ui.visuals().error_fg_color;
    if c.conflicts.is_empty() && skipped.is_none() {
        ui.weak("none");
    }
    for k in &c.conflicts {
        let colour = if matches!(k, Conflict::Cannot(_)) { err } else { warn };
        ui.colored_label(colour, k.text());
    }
    if let Some(n) = c.stock_differs.filter(|&n| n > 0) {
        ui.weak(format!("B's stock differs from A's in {n} cell{}", if n == 1 { "" } else { "s" }))
            .on_hover_text("Normal for another ECU. Absolute writes A's values over B's own calibration; Difference and Percent keep it.");
    }
    if let Some(reason) = skipped {
        ui.colored_label(err, format!("left out: {reason}"));
    }
}

fn cell_preview(ui: &mut egui::Ui, items: &[Item], b: &Built) {
    ui.separator();
    egui::CollapsingHeader::new("Values per map").id_salt("import-values").show(ui, |ui| {
        egui::ScrollArea::both().id_salt("import-values-scroll").max_height(220.0).show(ui, |ui| {
            for (i, c) in b.checks.iter().enumerate() {
                let Ok(t) = &c.transfer else { continue };
                let name = items.get(i).map_or("", |it| it.map.a_map.name.as_str());
                egui::CollapsingHeader::new(format!("{name}: {} cells", t.cells.len())).id_salt(("import-cells", i)).show(ui, |ui| {
                    if let Some(bm) = c.b_map.as_ref().filter(|bm| !bm.unit.trim().is_empty()) {
                        ui.weak(format!("Values in {} (B’s units)", bm.unit));
                    }
                    egui::Grid::new(("import-cell-grid", i)).striped(true).num_columns(7).spacing([16., 4.]).show(ui, |ui| {
                        for h in ["Cell", "A-ref", "A", "B-ref", "B now", "B after", ""] {
                            dialog::heading(ui, h);
                        }
                        ui.end_row();
                        for cell in t.cells.iter().take(CELL_ROWS) {
                            ui.label(format!("{},{}", cell.row + 1, cell.col + 1));
                            ui.monospace(fmt_num(cell.donor_original));
                            ui.monospace(fmt_num(cell.donor_edited));
                            ui.monospace(fmt_num(cell.recipient_original));
                            ui.monospace(fmt_num(cell.recipient_current));
                            ui.monospace(cell.stored.map_or_else(|| "–".to_string(), fmt_num));
                            let mut notes = Vec::new();
                            if cell.clamped {
                                notes.push("clamped".to_string());
                            }
                            if let Some(r) = &cell.refused {
                                notes.push(r.to_string());
                            }
                            if cell.outside_donor {
                                notes.push("outside A's axes".into());
                            }
                            ui.weak(notes.join(", "));
                            ui.end_row();
                        }
                    });
                    if t.cells.len() > CELL_ROWS {
                        ui.weak(format!("and {} more cells", t.cells.len() - CELL_ROWS));
                    }
                });
            }
        });
    });
}

fn byte_preview(ui: &mut egui::Ui, b: &Built) {
    let warn = ui.visuals().warn_fg_color;
    egui::CollapsingHeader::new(format!("Preview: B before and after ({} byte runs)", b.plan.proposal.patches.len()))
        .id_salt("import-preview")
        .default_open(true)
        .show(ui, |ui| {
            egui::ScrollArea::both().id_salt("import-preview-scroll").max_height(180.0).show(ui, |ui| {
                egui::Grid::new("import-preview-grid").striped(true).num_columns(4).spacing([18., 4.]).show(ui, |ui| {
                    for h in ["B address", "Before", "After", "Map"] {
                        dialog::heading(ui, h);
                    }
                    ui.end_row();
                    for p in b.plan.proposal.patches.iter().take(PREVIEW_ROWS) {
                        ui.monospace(format!("{:08X}", p.offset));
                        ui.monospace(hex_bytes(&p.before));
                        ui.monospace(RichText::new(hex_bytes(&p.after)).color(warn));
                        let map = b
                            .plan
                            .planned
                            .iter()
                            .find(|pl| pl.ranges.iter().any(|r| r.start < p.offset + p.after.len() && p.offset < r.end))
                            .map_or("", |pl| pl.donor_name.as_str());
                        ui.label(map);
                        ui.end_row();
                    }
                });
                if b.plan.proposal.patches.len() > PREVIEW_ROWS {
                    ui.weak(format!("and {} more runs", b.plan.proposal.patches.len() - PREVIEW_ROWS));
                }
            });
        });
}

fn apply_button(ui: &mut egui::Ui, b: &Built) -> egui::Response {
    let can_apply = !b.plan.proposal.is_empty();
    dialog::actions(ui, |ui| {
        let apply = dialog::primary(ui, "Apply to B", can_apply).on_hover_text("Write the preview into B as one undo step");
        let maps = b.plan.planned.len();
        let skipped = b.checks.len().saturating_sub(maps);
        let cells = b.plan.proposal.cells;
        let clamped = b.plan.proposal.clamped;
        let mut summary = format!("{maps} map{}, {cells} cell{}", if maps == 1 { "" } else { "s" }, if cells == 1 { "" } else { "s" });
        if skipped > 0 {
            summary.push_str(&format!(", {skipped} skipped"));
        }
        if clamped > 0 {
            summary.push_str(&format!(", {clamped} held at the cell limit"));
        }
        ui.label(summary).on_hover_text(b.plan.summary());
        apply
    })
    .inner
}

fn report_ui(ui: &mut egui::Ui, r: &Report) -> Option<Effect> {
    let mut save = None;
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        dialog::heading(ui, "Report");
        let label = if r.saved.is_some() { "Saved in B's project" } else { "Save report to B's project" };
        if ui
            .add_enabled(r.saved.is_none(), egui::Button::new(label))
            .on_hover_text("Link the report to B's project as a text file")
            .clicked()
        {
            save = Some(Effect::SaveReport { file_name: r.file_name.clone(), text: r.text.clone() });
        }
        if ui.button("Copy report").clicked() {
            ui.ctx().copy_text(r.text.clone());
        }
    });
    egui::ScrollArea::vertical().id_salt("import-report").max_height(160.0).show(ui, |ui| {
        ui.monospace(&r.text);
    });
    save
}

/// Work out each map and the combined plan. Sets the default Skip for maps
/// that write excluded bytes, unless the user chose.
fn build(items: &mut [Item], inputs: &Inputs) -> (Vec<Check>, TransferPlan, Vec<usize>) {
    let d_o = Image::new(inputs.donor_original.bytes.to_vec());
    let d_n = Image::new(inputs.donor.bytes.to_vec());
    let r_o = Image::new(inputs.recipient_original.bytes.to_vec());
    let r_c = Image::new(inputs.recipient.bytes.to_vec());
    let sides = transfer::Sides { donor_original: &d_o, donor_edited: &d_n, recipient_original: &r_o, recipient_current: &r_c };
    let checks: Vec<Check> = items.iter().map(|it| check(it, &sides, inputs)).collect();
    for (it, c) in items.iter_mut().zip(&checks) {
        if !it.skip_chosen {
            it.skip = c.conflicts.iter().any(|k| matches!(k, Conflict::Excluded { .. }));
        }
    }
    let mut plan_items = Vec::new();
    let mut plan_in = Vec::new();
    for (i, (it, c)) in items.iter().zip(&checks).enumerate() {
        if it.skip || !c.possible() {
            continue;
        }
        plan_in.push(PlanItem { donor: &it.map.a_map, recipient: c.b_map.as_ref(), options: options(it) });
        plan_items.push(i);
    }
    let plan = transfer::plan(&plan_in, &sides, &inputs.recipient_maps);
    (checks, plan, plan_items)
}

fn options(it: &Item) -> Options {
    let mut opts = Options::new(it.mode).axes(it.axes).review_units(it.units_reviewed);
    opts.original_map = it.stock.as_ref().and_then(|m| m.clone().ok());
    opts
}

/// One map on its own: where it goes, what it writes, its conflicts.
fn check(it: &Item, sides: &transfer::Sides, inputs: &Inputs) -> Check {
    let a = &it.map.a_map;
    let b_map = it.map.b_map.clone();
    let mut conflicts = Vec::new();
    let Some(bm) = &b_map else {
        let why = "not found in B".to_string();
        conflicts.push(Conflict::Cannot(why));
        return Check { b_map, axis: None, units: None, transfer: Err(SkipReason::NoMatch), stock_differs: None, conflicts };
    };
    let baseline = match &it.stock {
        Some(Ok(m)) => Some(m.as_ref()),
        Some(Err(reason)) => {
            conflicts.push(Conflict::Cannot(reason.clone()));
            return Check { b_map, axis: None, units: None, transfer: Err(SkipReason::NoMatch), stock_differs: None, conflicts };
        }
        None => None,
    };
    if baseline.is_some() && (a.potential || bm.potential || !inputs.recipient_maps.iter().any(|m| m == bm)) {
        conflicts.push(Conflict::Cannot("Choose confirmed donor and recipient definitions for an independent baseline.".into()));
    }
    let stock = baseline.unwrap_or(a);
    let axis = transfer::axis_match_from(stock, a, bm, sides);
    if !it.map.same_structure || axis != AxisMatch::Equal {
        let what = match &axis {
            AxisMatch::Equal => "A's layout does not hold in B, but B's map has the same size and breakpoints".to_string(),
            AxisMatch::RecipientMoved => {
                "B's breakpoints changed. Relative transfers sample its Original at current coordinates.".to_owned()
            }
            AxisMatch::SameSize => format!("{} in B has the same size with other axis breakpoints", bm.name),
            AxisMatch::DifferentSize if baseline.is_some() => {
                format!("Stock {} · A {} · B {}", stock.size_text(), a.size_text(), bm.size_text())
            }
            AxisMatch::DifferentSize => format!("{} in B is {}×{}, A's is {}×{}", bm.name, bm.columns, bm.rows, a.columns, a.rows),
            AxisMatch::Incompatible(s) => s.clone(),
        };
        conflicts.push(Conflict::StructureDiffers(what));
    }
    let r_cur = sides.recipient_current.data();
    let r_orig = sides.recipient_original.data();
    let diff_count = |x: &[Option<f64>], y: &[Option<f64>]| x.iter().zip(y).filter(|(p, q)| p != q).count();
    let b_now = compare::map_values(bm, r_cur, 0);
    let b_ref = compare::map_values(bm, r_orig, 0);
    let b_changed = diff_count(&b_now, &b_ref);
    if b_changed > 0 {
        conflicts.push(Conflict::RecipientChanged(b_changed));
    }
    let (units, stock_review) = transfer::review_sources(a, bm, baseline).map_or((None, None), |(u, s)| (Some(u), s));
    let stock_differs = units.as_ref().filter(|u| it.units_reviewed || !u.needs_review()).and_then(|u| {
        let u = stock_review.as_ref().unwrap_or(u);
        let a_ref = compare::map_values(stock, sides.donor_original.data(), 0);
        (a_ref.len() == b_ref.len()).then(|| {
            a_ref
                .iter()
                .zip(&b_ref)
                .filter(|(x, y)| match (x, y) {
                    (Some(p), Some(q)) => compare::physical_delta(u.convert_value(*p), *q) != 0.,
                    _ => x != y,
                })
                .count()
        })
    });
    if it.map.how.is_weak() {
        conflicts.push(Conflict::FoundByAxis(stock_differs));
    }
    let transfer = transfer::transfer_map(a, bm, sides, &options(it));
    let words: Vec<Range<usize>> = match &transfer {
        Ok(t) => t.cells.iter().filter(|c| c.proposed.is_some()).map(|c| c.offset..c.offset + bm.width()).collect(),
        Err(_) => vec![bm.extent()],
    };
    match &inputs.storage {
        Err(e) => conflicts.push(Conflict::Cannot(e.clone())),
        Ok([source, destination]) => {
            // Interpolation can sample multiple neighbouring source words.
            if !source.is_empty() && a.cell_ranges().into_iter().any(|w| protection::hit(source, w)) {
                conflicts.push(Conflict::Cannot("A includes configured checksum storage".into()));
            }
            if words.iter().any(|w| protection::hit(destination, w.clone())) {
                conflicts.push(Conflict::Cannot("A whole cell would overlap configured checksum storage in B".into()));
            }
        }
    }
    for e in &inputs.excluded {
        let hit = words.iter().filter(|w| w.start < e.range.end && e.range.start < w.end).fold(None::<Range<usize>>, |acc, w| {
            let w = w.start.max(e.range.start)..w.end.min(e.range.end);
            Some(acc.map_or(w.clone(), |a| a.start.min(w.start)..a.end.max(w.end)))
        });
        if let Some(bytes) = hit {
            conflicts.push(Conflict::Excluded { why: e.why.clone(), bytes });
        }
    }
    if let Err(reason) = &transfer {
        conflicts.push(Conflict::Cannot(reason.to_string()));
    }
    Check { b_map, axis: Some(axis), units, transfer, stock_differs, conflicts }
}

/// The axis choices that make sense, or `None` when there is no choice.
fn axis_choices(m: Option<&AxisMatch>) -> Option<Vec<AxisPolicy>> {
    match m? {
        AxisMatch::SameSize => Some(vec![AxisPolicy::Refuse, AxisPolicy::ByIndex, AxisPolicy::Interpolate]),
        AxisMatch::DifferentSize => Some(vec![AxisPolicy::Refuse, AxisPolicy::Interpolate]),
        _ => None,
    }
}

/// "B 0x12345 (name) · by bytes".
fn destination(it: &Item, c: &Check) -> String {
    match &c.b_map {
        None => "not found in B".into(),
        Some(bm) => {
            let own = if bm.name != it.map.a_map.name { format!(" ({})", bm.name) } else { String::new() };
            let moved = bm.address as i64 - it.map.a_map.address as i64;
            format!("{:X}h{own}\n{} · moved {}", bm.address, it.map.how.label(), fmt_offset(moved))
        }
    }
}

/// "16 cells, B 80 → 90 …".
fn writes_text(c: &Check) -> String {
    match &c.transfer {
        Err(_) => "nothing".into(),
        Ok(t) => {
            let n = t.cells.iter().filter(|c| c.stored.is_some()).count();
            if n == 0 {
                return if t.warnings.is_empty() {
                    "No changed cells.".into()
                } else {
                    format!("No changed cells. {}", t.warnings.join(" · "))
                };
            }
            let change: Vec<f64> = t.cells.iter().filter_map(|c| c.stored.map(|s| s - c.recipient_current)).collect();
            let biggest = change.iter().copied().fold(0.0_f64, |m, v| if v.abs() > m.abs() { v } else { m });
            let mut s = format!(
                "{n} cell{}, {} {}",
                if n == 1 { "" } else { "s" },
                t.mode.label(),
                match t.placement {
                    transfer::Placement::CellByCell => "cell by cell",
                    transfer::Placement::ByIndex => "by index",
                    transfer::Placement::Interpolated => "interpolated",
                }
            );
            s.push_str(&format!("\nlargest change in B {}", fmt_signed(biggest)));
            if t.proposal.clamped > 0 {
                s.push_str(&format!(", {} clamped", t.proposal.clamped));
            }
            for w in &t.warnings {
                s.push_str(&format!("\n{w}"));
            }
            s
        }
    }
}

fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Absolute => "A's values",
        Mode::Difference => "Difference",
        Mode::Percent => "Ratio",
    }
}

fn mode_tip(m: Mode) -> &'static str {
    match m {
        Mode::Absolute => "Absolute: B gets A's values",
        Mode::Difference => "B's original + (A − A's original): A's change added to B",
        Mode::Percent => "B's original × (A ÷ A's original): A's change as a ratio. Only for ratio-scale quantities",
    }
}

fn hash_cached(cache: &mut Vec<(Arc<Vec<u8>>, String)>, bytes: &Arc<Vec<u8>>) -> String {
    if let Some((_, h)) = cache.iter().find(|(b, _)| Arc::ptr_eq(b, bytes)) {
        return h.clone();
    }
    let h = sha256_hex(bytes);
    cache.push((bytes.clone(), h.clone()));
    if cache.len() > 8 {
        cache.remove(0);
    }
    h
}

fn hex_bytes(b: &[u8]) -> String {
    const SHOWN: usize = 24;
    let mut s: Vec<String> = b.iter().take(SHOWN).map(|x| format!("{x:02X}")).collect();
    if b.len() > SHOWN {
        s.push(format!("… ({} bytes)", b.len()));
    }
    s.join(" ")
}

fn fmt_offset(o: i64) -> String {
    crate::compare::common::fmt_offset(o)
}

fn fmt_num(v: f64) -> String {
    // The transfer may have a one-count delta on a high-resolution map.
    // Keep the usual compact display only if it still identifies the value.
    let short = if v.abs() >= 1000.0 || v.fract() == 0.0 {
        format!("{v:.0}")
    } else if v.abs() >= 10.0 {
        format!("{v:.2}")
    } else {
        format!("{v:.3}")
    };
    if short.parse::<f64>().is_ok_and(|shown| compare::physical_delta(shown, v) == 0.) { short } else { v.to_string() }
}

fn fmt_signed(v: f64) -> String {
    if v > 0.0 { format!("+{}", fmt_num(v)) } else { fmt_num(v) }
}

#[cfg(test)]
mod tests;
