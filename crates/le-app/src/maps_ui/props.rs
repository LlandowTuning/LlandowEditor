//! The map properties dialog, used both to define a map from the hex selection
//! (`K`) and to change an existing one (SPEC3 MAP-2, MAP-11).
//!
//! Grouped as a WinOLS user expects: identity (name, ID, description, folder,
//! comment), storage (address, size, data type, order, spare bytes between
//! cells and rows, bit field, transpose and mirror), conversion (factor,
//! offset, a leading offset, reciprocal, unit, decimals, bounds), the two axes
//! (counted, typed in, from memory, or inside the map before each row), and
//! number-to-text. Tools work the factor and offset out from two points or
//! from a formula f(x). Our own layout and wording.
//!
//! The size can be typed or picked from the shapes that fit the selected cells,
//! or chosen directly. A live preview shows the values (as a
//! line for a curve, as a coloured grid for a table), the byte range and any
//! overlap with other maps.

use eframe::egui::{self, Key, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use le_core::DataMode;
use le_core::maps::{self, Axis, AxisSource, BitField, Domain, Formula, MapDef};
use le_core::selection::Mode;

use crate::grid::HexGrid;

use super::controls::{storage_picker, value_table_picker};
use le_ui::dialog;

/// One axis's fields.
#[derive(Clone)]
pub struct AxisForm {
    pub stride: u32,
    pub backwards: bool,
    pub encoding: maps::AxisEncoding,
    source_metadata: Option<Box<maps::SourceMetadata>>,
    pub name: String,
    pub unit: String,
    pub kind: AxisKind,
    /// Fixed values, separated by spaces, commas or semicolons.
    pub values: String,
    pub address: String,
    pub storage: DataMode,
    pub signed: bool,
    pub factor: f64,
    pub offset: f64,
    /// A formula of the stored number `x` (empty: the factor and offset), and
    /// the optional way back from a shown value `y`.
    pub formula_shown: String,
    pub formula_stored: String,
    note: Option<FormulaNote>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AxisKind {
    Index,
    Fixed,
    Memory,
    /// Inside the map, just before each row's (or column's) values.
    InRow,
}

impl AxisForm {
    fn of(axis: &Axis, storage: DataMode) -> AxisForm {
        let mut f = AxisForm {
            stride: axis.stride,
            backwards: axis.backwards,
            encoding: axis.encoding,
            source_metadata: axis.source_metadata.clone(),
            name: axis.name.clone(),
            unit: axis.unit.clone(),
            kind: AxisKind::Index,
            values: String::new(),
            address: String::new(),
            storage,
            signed: false,
            factor: 1.0,
            offset: 0.0,
            formula_shown: String::new(),
            formula_stored: String::new(),
            note: None,
        };
        let set_formula = |f: &Option<Formula>| {
            if let Some(f) = f { (formula_shown_of(f), formula_stored_of(f)) } else { (String::new(), String::new()) }
        };
        match &axis.source {
            AxisSource::Index => {}
            AxisSource::Fixed { values } => {
                f.kind = AxisKind::Fixed;
                f.values = values.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
            }
            AxisSource::Memory { address, storage, signed, factor, offset, formula } => {
                f.kind = AxisKind::Memory;
                f.address = format!("{address:X}");
                (f.storage, f.signed, f.factor, f.offset) = (*storage, *signed, *factor, *offset);
                (f.formula_shown, f.formula_stored) = set_formula(formula);
            }
            AxisSource::EmbeddedInRow { storage, signed, factor, offset, formula } => {
                f.kind = AxisKind::InRow;
                (f.storage, f.signed, f.factor, f.offset) = (*storage, *signed, *factor, *offset);
                (f.formula_shown, f.formula_stored) = set_formula(formula);
            }
        }
        f
    }

    fn axis(&self, which: &str, precision: Option<u8>, points: u32) -> Result<Axis, String> {
        let source = match self.kind {
            AxisKind::Index => AxisSource::Index,
            AxisKind::Fixed => {
                let values: Result<Vec<f64>, _> =
                    self.values.split([' ', ',', ';', '\t']).filter(|t| !t.is_empty()).map(|t| t.parse::<f64>()).collect();
                AxisSource::Fixed { values: values.map_err(|_| format!("the {which} axis values must be numbers, separated by spaces"))? }
            }
            AxisKind::Memory => {
                let address = parse_hex(&self.address).map_err(|e| format!("{which} axis: {e}"))?;
                let (factor, offset, formula) = self.conversion(which)?;
                AxisSource::Memory {
                    address,
                    storage: self.storage,
                    signed: self.signed && !self.storage.is_float(),
                    factor,
                    offset,
                    formula,
                }
            }
            AxisKind::InRow => {
                let (factor, offset, formula) = self.conversion(which)?;
                AxisSource::EmbeddedInRow {
                    storage: self.storage,
                    signed: self.signed && !self.storage.is_float(),
                    factor,
                    offset,
                    formula,
                }
            }
        };
        let memory = self.kind == AxisKind::Memory;
        let mut source_metadata = self.source_metadata.clone();
        if let Some(info) = &mut source_metadata
            && (self.kind != AxisKind::Index || info.labels.len() != points as usize)
        {
            info.labels.clear();
        }
        Ok(Axis {
            name: self.name.trim().into(),
            unit: self.unit.trim().into(),
            source,
            precision,
            stride: if memory { self.stride } else { 0 },
            backwards: memory && self.backwards,
            encoding: if memory { self.encoding } else { maps::AxisEncoding::Direct },
            source_metadata,
        })
    }

    /// The factor and offset, and the formula when the typed one is not a
    /// straight line (a straight line goes into the factor and offset).
    fn conversion(&self, which: &str) -> Result<(f64, f64, Option<Formula>), String> {
        match formula_from(&self.formula_shown, &self.formula_stored).map_err(|e| format!("{which} axis formula: {e}"))? {
            Typed::None => {
                if self.factor == 0.0 || !self.factor.is_finite() {
                    return Err(format!("the {which} axis factor must not be 0"));
                }
                Ok((self.factor, self.offset, None))
            }
            Typed::Line(s) if s.pre_offset == 0.0 && !s.reciprocal => Ok((s.factor, s.offset, None)),
            Typed::Line(_) | Typed::Curve => {
                let f = Formula::new(
                    self.formula_shown.trim(),
                    (!self.formula_stored.trim().is_empty()).then(|| self.formula_stored.trim().to_string()),
                );
                Ok((self.factor, self.offset, Some(f)))
            }
        }
    }
}

fn formula_shown_of(f: &Formula) -> String {
    f.to_shown().to_string()
}

fn formula_stored_of(f: &Formula) -> String {
    f.to_stored().unwrap_or("").to_string()
}

/// What the formula fields hold.
enum Typed {
    /// Nothing typed: the factor and offset apply.
    None,
    /// A straight line or reciprocal, with no way back typed: kept as factor and offset.
    Line(maps::Scaling),
    /// Anything else, kept as a formula.
    Curve,
}

/// Read the two formula fields: an inline error when one does not parse.
fn formula_from(shown: &str, stored: &str) -> Result<Typed, String> {
    let (shown, stored) = (shown.trim(), stored.trim());
    if shown.is_empty() {
        return if stored.is_empty() { Ok(Typed::None) } else { Err("\"to stored\" needs a \"to shown\" formula too".into()) };
    }
    Formula::new(shown, (!stored.is_empty()).then(|| stored.to_string())).check()?;
    if stored.is_empty()
        && let Ok(s) = maps::scaling_from_formula(shown)
    {
        return Ok(Typed::Line(s));
    }
    Ok(Typed::Curve)
}

/// The domain includes signedness, storage and any map bit field. Monotonicity
/// checks can visit the entire domain, so each form caches its own result.
#[derive(Clone)]
struct FormulaNote {
    shown: String,
    stored: String,
    domain: Domain,
    result: Result<String, String>,
}

fn formula_feedback(ui: &mut Ui, cache: &mut Option<FormulaNote>, shown: &str, stored: &str, domain: Domain) {
    if shown.trim().is_empty() && stored.trim().is_empty() {
        return;
    }
    if cache.as_ref().is_none_or(|note| note.shown != shown || note.stored != stored || note.domain != domain) {
        *cache = Some(FormulaNote { shown: shown.into(), stored: stored.into(), domain, result: editing_note(shown, stored, domain) });
    }
    let note = match &cache.as_ref().expect("computed above").result {
        Ok(t) => egui::RichText::new(t).weak(),
        Err(e) => egui::RichText::new(e).color(crate::theme::pal().warning()),
    };
    ui.label("");
    ui.scope(|ui| {
        ui.set_max_width(290.0);
        ui.add(egui::Label::new(note).wrap());
    });
    ui.end_row();
}

/// A sentence on whether a map or axis with these formulas can be edited.
fn editing_note(shown: &str, stored: &str, domain: Domain) -> Result<String, String> {
    match formula_from(shown, stored)? {
        Typed::None => Ok(String::new()),
        Typed::Line(_) => Ok("a straight line or reciprocal: kept as the factor and offset, no formula".into()),
        Typed::Curve => {
            Ok(Formula::new(shown.trim(), (!stored.trim().is_empty()).then(|| stored.trim().to_string())).editing(domain).label())
        }
    }
}

/// Properties edits a draft. Keep a separate snapshot because editing named
/// scales can change the form's base definition as well as its text fields.
pub(super) struct SourceEdit {
    pub original: MapDef,
    pub destination: Option<String>,
    pub reason: String,
    alternatives: Vec<String>,
    generation: Option<u64>,
}

impl SourceEdit {
    pub fn new(project: &super::Project, map: &MapDef) -> Self {
        Self {
            original: map.clone(),
            destination: super::save_destination(project).map(|p| p.pack_id.clone()),
            reason: String::new(),
            alternatives: Vec::new(),
            generation: None,
        }
    }

    pub fn refresh(&mut self, project: &super::Project) {
        if self.generation == Some(project.pack_generation()) {
            return;
        }
        self.generation = Some(project.pack_generation());
        let rows: Vec<_> = project
            .pack_list()
            .flat_map(|(p, _)| &p.maps)
            .filter(|m| m.element_id == self.original.element_id && m.address == self.original.address)
            .cloned()
            .collect();
        let alternatives = if super::manager::copy::needs_review(&rows) {
            rows.iter().map(crate::services::plugins::review_scan::summary).collect()
        } else {
            Vec::new()
        };
        if alternatives != self.alternatives {
            self.alternatives = alternatives;
            self.reason.clear();
        }
    }

    pub fn reviewed(&self) -> bool {
        self.alternatives.is_empty() || !self.reason.trim().is_empty()
    }

    fn review(&mut self, ui: &mut Ui) {
        if self.alternatives.is_empty() {
            return;
        }
        ui.collapsing(format!("Compare definitions at {:X}", self.original.address), |ui| {
            for text in &self.alternatives {
                ui.label(text);
            }
        });
        ui.horizontal(|ui| {
            let label = ui.label("Reason for this choice");
            ui.add(egui::TextEdit::singleline(&mut self.reason).hint_text("Required for conflicting maps").char_limit(180))
                .labelled_by(label.id);
        });
    }

    fn choose_destination(&mut self, ui: &mut Ui, packs: &[(String, String)]) {
        let current = match &self.destination {
            Some(id) => packs.iter().find(|(key, _)| key == id).map_or("Choose a map set", |(_, name)| name.as_str()),
            None => super::MY_MAPS,
        };
        let combo = egui::ComboBox::from_id_salt("save-map-to").selected_text(current).width(152.).truncate().show_ui(ui, |ui| {
            if !packs.iter().any(|(_, name)| name == super::MY_MAPS) {
                ui.selectable_value(&mut self.destination, None, super::MY_MAPS);
            }
            for (id, name) in packs {
                let response = ui.selectable_value(&mut self.destination, Some(id.clone()), name);
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, self.destination.as_ref() == Some(id), format!("Save to {name}"))
                });
            }
        });
        combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Destination map set"));
        ui.label("Save to");
    }
}

/// The dialog's fields.
pub struct MapForm {
    /// Changing this map of this pack; `None` defines a new one.
    pub editing: Option<String>,
    /// The map as it was (keeps its ID, element and anything not shown here).
    pub(super) base: MapDef,
    pub(super) source: Option<SourceEdit>,
    pub name: String,
    pub symbol: String,
    pub description: String,
    pub folder: String,
    pub comment: String,
    pub address: String,
    pub columns: u32,
    pub rows: u32,
    pub storage: DataMode,
    pub signed: bool,
    pub column_major: bool,
    pub rows_reversed: bool,
    /// Spare bytes after each cell and after each row (column, by columns).
    pub cell_stride: u32,
    pub row_stride: u32,
    /// The values are bit fields: from bit `bit_offset`, `bit_width` bits.
    pub bit_field: bool,
    pub bit_offset: u8,
    pub bit_width: u8,
    pub factor: f64,
    pub offset: f64,
    /// Added to the stored number before the factor.
    pub pre_offset: f64,
    /// Shown value = factor / (stored + leading offset) + offset.
    pub reciprocal: bool,
    pub unit: String,
    pub precision: Option<u8>,
    /// Bounds as typed; empty is none.
    pub bound_min: String,
    pub bound_max: String,
    /// Number-to-text, one `number = text` a line.
    pub texts: String,
    pub transpose: bool,
    pub mirror_x: bool,
    pub mirror_y: bool,
    /// Refused edits in the map window.
    pub read_only: bool,
    /// The `+`/`-` step in shown units, and steps in a coarse (Ctrl) step, as
    /// typed; empty is the default.
    pub step: String,
    pub coarse_steps: String,
    /// A formula of x, the stored number, for the Tools tab.
    pub formula: String,
    /// The map's own non-linear conversion: shown = f(x), and the optional
    /// way back stored = g(y). Empty: the factor and offset apply.
    pub formula_shown: String,
    pub formula_stored: String,
    scale_draft: ScaleDraft,
    /// The shared value table the map names, and the choice the pack offers
    /// (ID, name); empty when the pack has none.
    pub value_table: Option<String>,
    pub tables: Vec<(String, String)>,
    /// The symbols that feed the map's axes and output (by symbol ID), and the
    /// choice the pack offers (ID, name and address); empty when it has none.
    pub inputs: le_core::symbols::Inputs,
    pub symbols: Vec<(String, String)>,
    /// The editability note, worked out once per formula and storage.
    note: Option<FormulaNote>,
    pub x: AxisForm,
    pub y: AxisForm,
    /// The user pack a new map goes into; `None` makes a new one.
    pub pack: Option<String>,
    pub recognise: bool,
    /// Cells the selection held (when defining).
    pub selected: usize,
    pub tab: Tab,
    pub error: Option<String>,
    first_frame: bool,
    /// The two-point scaling wizard: open, and its five fields (stored and value
    /// of two points, then a stored number to test).
    pub wizard: Option<[String; 5]>,
    /// New maps: select the cells behind it once it is created.
    pub select_next: bool,
    examples: examples::Examples,
    reciprocal_points: [String; 7],
}

/// The dialog's tabs, as in WinOLS.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Tab {
    Map,
    X,
    Y,
    Texts,
    Comment,
    Tools,
}

/// What the dialog asked for this frame.
pub enum Outcome {
    Open,
    Cancel,
    HideSource,
    Save { map: MapDef, copy_to_default: bool },
}

pub fn parse_hex(text: &str) -> Result<u64, String> {
    let t = text.trim();
    let h = t.trim_start_matches("0x").trim_start_matches("0X").trim_start_matches('$');
    u64::from_str_radix(h, 16).map_err(|_| format!("\"{t}\" is not a hex address"))
}

impl MapForm {
    fn of(map: &MapDef, editing: Option<String>) -> MapForm {
        MapForm {
            editing,
            source: None,
            name: map.name.clone(),
            symbol: map.symbol.clone(),
            description: map.description.clone(),
            folder: map.folder.clone(),
            comment: map.comment.clone(),
            address: format!("{:X}", map.address),
            columns: map.columns,
            rows: map.rows,
            storage: map.storage,
            signed: map.signed,
            column_major: map.column_major,
            rows_reversed: map.rows_reversed,
            cell_stride: map.cell_stride,
            row_stride: map.row_stride,
            bit_field: map.bits.is_some(),
            bit_offset: map.bits.map_or(0, |b| b.offset),
            bit_width: map.bits.map_or(1, |b| b.width),
            factor: map.factor,
            offset: map.offset,
            pre_offset: map.pre_offset,
            reciprocal: map.reciprocal,
            unit: map.unit.clone(),
            precision: map.precision,
            bound_min: map.bounds.min.map_or(String::new(), |v| v.to_string()),
            bound_max: map.bounds.max.map_or(String::new(), |v| v.to_string()),
            texts: maps::value_texts_text(&map.value_texts),
            transpose: map.transpose,
            mirror_x: map.mirror_x,
            mirror_y: map.mirror_y,
            read_only: map.read_only,
            step: map.step.map_or(String::new(), |v| v.to_string()),
            coarse_steps: map.coarse_steps.map_or(String::new(), |v| v.to_string()),
            formula: String::new(),
            formula_shown: map.formula.as_ref().map_or(String::new(), formula_shown_of),
            formula_stored: map.formula.as_ref().map_or(String::new(), formula_stored_of),
            scale_draft: ScaleDraft::default(),
            value_table: map.value_table.clone(),
            tables: Vec::new(),
            inputs: map.inputs.clone(),
            symbols: Vec::new(),
            note: None,
            x: AxisForm::of(&map.x_axis, map.storage),
            y: AxisForm::of(&map.y_axis, map.storage),
            pack: None,
            recognise: false,
            selected: 0,
            tab: Tab::Map,
            error: None,
            first_frame: true,
            wizard: None,
            select_next: false,
            examples: Default::default(),
            reciprocal_points: Default::default(),
            base: map.clone(),
        }
    }

    /// Change an existing map.
    pub fn edit(map: &MapDef) -> MapForm {
        MapForm::of(map, Some(map.map_id.clone()))
    }

    /// A new map from the hex view: its selection's start and shape, its data
    /// type and conversion. The size is, in order: a rectangle's own; whole rows of the hex view; one curve.
    pub fn from_grid(grid: &HexGrid, element_id: &str) -> MapForm {
        let layout = grid.layout();
        let sel = grid.full_selection();
        let ranges = grid.target_ranges();
        let mode = grid.view.mode;
        let w = mode.width();
        let start = ranges.first().map_or(grid.cursor, |r| r.start);
        let cells: usize = ranges.iter().map(|r| r.len() / w).sum::<usize>().max(1);
        let maps::GridSize { columns, rows } = match (&sel.mode, sel.blocks.as_slice()) {
            (Mode::Rectangle, [b]) if sel.cells.is_empty() => {
                let ((r0, c0), (r1, c1)) = (layout.row_col(b.a), layout.row_col(b.b));
                maps::GridSize::new((c0.abs_diff(c1) + 1) as u32, (r0.abs_diff(r1) + 1) as u32)
            }
            _ if cells > grid.columns && cells.is_multiple_of(grid.columns) => {
                maps::GridSize::new(grid.columns as u32, (cells / grid.columns) as u32)
            }
            _ => maps::layout_from(cells.min(maps::MAX_CELLS), 1),
        };
        let view = &grid.view;
        let mut map = MapDef::new(&format!("Map at {start:X}"), element_id, start as u64, columns, rows, mode);
        map.signed = view.signed;
        if view.scaled() {
            map.factor = view.factor;
            map.offset = view.offset;
        }
        map.unit = view.unit.clone();
        let mut form = MapForm::of(&map, None);
        form.selected = cells;
        form
    }

    /// Expect another map of the same size, type and folder as this one.
    pub fn lay_out_as(&mut self, map: &MapDef) {
        (self.columns, self.rows, self.storage, self.signed) = (map.columns, map.rows, map.storage, map.signed);
        (self.column_major, self.rows_reversed) = (map.column_major, map.rows_reversed);
        (self.cell_stride, self.row_stride) = (map.cell_stride, map.row_stride);
        self.folder.clone_from(&map.folder);
    }

    /// The map these fields describe, keeping the ID and anything not shown.
    pub fn map(&self) -> Result<MapDef, String> {
        let mut m = self.base.clone();
        m.name = self.name.trim().into();
        m.symbol = self.symbol.trim().into();
        m.description = self.description.trim().into();
        m.folder = self.folder.trim().trim_matches('/').into();
        m.comment = self.comment.clone();
        m.address = parse_hex(&self.address)?;
        m.columns = self.columns;
        m.rows = self.rows;
        m.storage = self.storage;
        m.signed = self.signed && !self.storage.is_float();
        m.column_major = self.column_major;
        m.rows_reversed = self.rows_reversed;
        m.cell_stride = self.cell_stride;
        m.row_stride = self.row_stride;
        m.bits = (self.bit_field && !self.storage.is_float()).then_some(BitField { offset: self.bit_offset, width: self.bit_width });
        m.factor = self.factor;
        m.offset = self.offset;
        m.pre_offset = self.pre_offset;
        m.reciprocal = self.reciprocal;
        m.formula = None;
        match formula_from(&self.formula_shown, &self.formula_stored).map_err(|e| format!("Formula: {e}"))? {
            Typed::None => {}
            // A straight line is the factor and offset, not a formula.
            Typed::Line(s) => (m.factor, m.offset, m.pre_offset, m.reciprocal) = (s.factor, s.offset, s.pre_offset, s.reciprocal),
            Typed::Curve => {
                m.formula = Some(Formula::new(
                    self.formula_shown.trim(),
                    (!self.formula_stored.trim().is_empty()).then(|| self.formula_stored.trim().to_string()),
                ))
            }
        }
        m.unit = self.unit.trim().into();
        m.precision = self.precision;
        let bound = |t: &str, which: &str| -> Result<Option<f64>, String> {
            let t = t.trim().replace(',', ".");
            if t.is_empty() {
                return Ok(None);
            }
            t.parse::<f64>().ok().filter(|v| v.is_finite()).map(Some).ok_or(format!("the {which} bound \"{t}\" is not a number"))
        };
        m.bounds = maps::Bounds { min: bound(&self.bound_min, "lowest")?, max: bound(&self.bound_max, "highest")? };
        m.value_texts = maps::parse_value_texts(&self.texts).map_err(|e| format!("Texts: {e}"))?;
        // A shared table replaces the map's own texts.
        m.value_table = self.value_table.clone();
        if m.value_table.is_some() {
            m.value_texts.clear();
        }
        m.inputs = self.inputs.clone();
        m.transpose = self.transpose;
        m.mirror_x = self.mirror_x;
        m.mirror_y = self.mirror_y;
        m.read_only = self.read_only;
        m.step = {
            let t = self.step.trim().replace(',', ".");
            match t.parse::<f64>() {
                _ if t.is_empty() => None,
                Ok(v) if v.is_finite() && v > 0.0 => Some(v),
                _ => return Err(format!("the step \"{t}\" is not a number above 0")),
            }
        };
        m.coarse_steps = {
            let t = self.coarse_steps.trim();
            match t.parse::<u32>() {
                _ if t.is_empty() => None,
                Ok(v) if v >= 1 => Some(v),
                _ => return Err(format!("the coarse step \"{t}\" is not a whole number of steps")),
            }
        };
        m.x_axis = self.x.axis("X", m.x_axis.precision, m.columns)?;
        m.y_axis = self.y.axis("Y", m.y_axis.precision, m.rows)?;
        // A formula's nearest line goes in the factor and offset, as the files keep it.
        m.sync_linear_fit();
        Ok(m)
    }

    /// Show the dialog. `others` are every other map (with their pack names),
    /// for the overlap check; `user_packs` the packs a new map may go into.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        grid: &HexGrid,
        others: &[(&str, &MapDef)],
        user_packs: &[(String, String)],
        new_pack_name: &str,
        writable: bool,
    ) -> (Outcome, Option<Rect>) {
        let mut outcome = Outcome::Open;
        let mut open = true;
        let inspect = self.source.is_some() && !writable;
        let title = if self.editing.is_some() { format!("Properties of {}", self.base.name) } else { "Define map".to_string() };
        // Out of the way of the hex view's left side, where the selection usually is.
        let screen = ctx.content_rect();
        let shown = dialog::window(ctx, title)
            .id(egui::Id::unique(("map-form", self.editing.clone())))
            .open(&mut open)
            .resizable(true)
            .default_pos(Pos2::new(screen.right() - 560.0, screen.top() + 90.0))
            .default_size([516., (screen.height() - 48.).clamp(300., 760.)])
            .show(ctx, |ui| {
                use crate::kit::{TabItem, tabs};
                let pages = [
                    TabItem::new(Tab::Map, "Map"),
                    TabItem::new(Tab::X, "X axis"),
                    TabItem::new(Tab::Y, "Y axis"),
                    TabItem::new(Tab::Texts, "Texts"),
                    TabItem::new(Tab::Comment, "Comment"),
                    TabItem::new(Tab::Tools, "Tools"),
                ];
                let pages = if inspect { &pages[..pages.len() - 1] } else { &pages[..] };
                if let Some(tab) = tabs(ui, self.tab, pages) {
                    self.tab = tab;
                }
                if writable && self.source.is_some() {
                    ui.horizontal_wrapped(|ui| {
                        ui.weak("Saving hides the original map in this project.");
                        if ui.button("Hide map").on_hover_text("Hide the original without saving any edits.").clicked() {
                            outcome = Outcome::HideSource;
                        }
                    });
                }

                // The preview and save controls stay in reach on long forms. Each tab
                // keeps its own scroll position, including the advanced conversion grid.
                let chart = match (self.rows, self.columns) {
                    (1, 1) => 28.,
                    (1, _) | (_, 1) => 118.,
                    (r, _) => r.min(10) as f32 * 14. + if r > 10 || self.columns > 16 { 24. } else { 0. },
                };
                let preview_height = (ui.available_height() * 0.34).clamp(78., (chart + 36.).max(78.));
                let field_height = (ui.available_height() - preview_height - 66.).max(98.);
                let width = ui.available_width();
                egui::ScrollArea::both().id_salt(("map-form-fields", self.tab)).max_height(field_height).auto_shrink([false, true]).show(
                    ui,
                    |ui| {
                        ui.set_max_width(width);
                        if inspect {
                            self.source_fields(ui);
                        } else {
                            if let Some(source) = &mut self.source {
                                source.review(ui);
                            }
                            self.fields(ui, grid.cursor, user_packs, new_pack_name);
                        }
                    },
                );
                ui.separator();
                egui::ScrollArea::vertical().id_salt("map-form-preview").max_height(preview_height).auto_shrink([false, true]).show(
                    ui,
                    |ui| {
                        if let Some(e) = &self.error {
                            crate::kit::notice(ui, crate::chrome::icon::WARNING, ui.visuals().error_fg_color, e);
                        }
                        if !writable {
                            ui.weak("This project is read-only.");
                        }
                        self.preview(ui, grid, others, inspect);
                    },
                );
                dialog::actions(ui, |ui| {
                    if inspect {
                        if dialog::secondary(ui, "Close", true).clicked() {
                            outcome = Outcome::Cancel;
                        }
                        return;
                    }
                    let cancel = dialog::secondary(ui, "Cancel", true).clicked();
                    let label = if self.editing.is_some() { "Save" } else { "Create" };
                    if self.editing.is_none() {
                        ui.checkbox(&mut self.select_next, "Then select the space after it")
                            .on_hover_text("Ready to define the next map there, instead of opening this one");
                    }
                    // Enter saves, except in the comment, where it is a new line.
                    let multiline = [egui::Id::unique("map-form-comment"), egui::Id::unique("map-form-texts")];
                    let enter = ui.input(|i| i.key_pressed(Key::Enter))
                        && !ui.ctx().memory(|m| m.focused().is_some_and(|f| multiline.contains(&f)));
                    let ready = writable && self.source.as_ref().is_none_or(SourceEdit::reviewed);
                    let save = dialog::primary(ui, label, ready).clicked();
                    if let Some(source) = &mut self.source {
                        source.choose_destination(ui, user_packs);
                    }
                    let copy_to_default = self.source.is_none() && self.editing.is_some() && self.base.potential && {
                        dialog::secondary(ui, &format!("Save to {new_pack_name}"), writable)
                            .on_hover_text(format!("Save a confirmed copy with these changes in {new_pack_name}."))
                            .clicked()
                    };
                    if ready && (save || copy_to_default || (enter && !egui::Popup::is_any_open(ctx))) {
                        match self.map().and_then(|m| m.validate(grid.image.len()).map(|_| m)) {
                            Ok(map) => outcome = Outcome::Save { map, copy_to_default },
                            Err(e) => self.error = Some(e),
                        }
                    }
                    if cancel {
                        outcome = Outcome::Cancel;
                    }
                });
            });
        if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
            outcome = Outcome::Cancel;
        }
        (outcome, shown.map(|r| r.response.rect))
    }

    /// Show selectable text instead of a disabled editor. The tabs, preview,
    /// metadata and long lists of breakpoints remain available for inspection.
    fn source_fields(&self, ui: &mut Ui) {
        let map = &self.base;
        ui.weak(if map.potential { "Potential map · Read-only" } else { "Source map · Read-only" });
        match self.tab {
            Tab::Map | Tab::Tools => {
                egui::Grid::new("source-map").num_columns(2).spacing([12., 5.]).show(ui, |ui| {
                    let mut row = |title: &str, value: &str| {
                        if !value.is_empty() {
                            ui.weak(title);
                            ui.label(value);
                            ui.end_row();
                        }
                    };
                    row("Name", &map.name);
                    row("ID", &map.symbol);
                    row("Description", &map.description);
                    row("Folder", &map.folder);
                    row("Start address", &format!("{:08X}", map.address));
                    row("Size", &map.size_text().to_string());
                    row("Data", map.storage.label());
                    if map.signed {
                        row("Sign", "Signed");
                    }
                    if let Some(bits) = map.bits {
                        row("Bit field", &bits.label());
                    }
                    row("Order", if map.column_major { "By columns" } else { "By rows" });
                    if !map.is_contiguous() {
                        row("Spare bytes", &format!("{} per cell · {} per line", map.cell_stride, map.row_stride));
                    }
                    for (active, label) in [
                        (map.transpose, "Transposed"),
                        (map.mirror_x, "Columns reversed"),
                        (map.mirror_y, "Rows and Y axis reversed"),
                        (map.rows_reversed, "Stored rows reversed"),
                    ] {
                        if active {
                            row("Display", label);
                        }
                    }
                    row("Unit", &map.unit);
                    row("Conversion", &map.formula_text());
                    row("To stored", &self.formula_stored);
                    row("Decimals", &map.digits().to_string());
                    if !map.bounds.is_none() {
                        row("Bounds", &map.bounds.label());
                    }
                    row("Step", &self.step);
                    row("Coarse steps", &self.coarse_steps);
                    for scale in &map.scales {
                        row(&scale.name, &format!("{} {}", scale.formula.to_shown(), scale.unit));
                    }
                    for (role, input) in [("X input", &map.inputs.x), ("Y input", &map.inputs.y), ("Output", &map.inputs.output)] {
                        if let Some(id) = input {
                            row(role, self.symbols.iter().find(|(key, _)| key == id).map_or(id.as_str(), |(_, name)| name.as_str()));
                        }
                    }
                });
            }
            Tab::X | Tab::Y => {
                let axis = if self.tab == Tab::X { &self.x } else { &self.y };
                ui.strong(format!("{} {}", axis.name, axis.unit).trim());
                match axis.kind {
                    AxisKind::Index => {
                        ui.label("Counted breakpoints");
                    }
                    AxisKind::Fixed => {
                        ui.label(&axis.values);
                    }
                    AxisKind::Memory | AxisKind::InRow => {
                        if axis.kind == AxisKind::Memory {
                            let order = if axis.backwards { "Backwards" } else { "Forwards" };
                            let encoding = match axis.encoding {
                                maps::AxisEncoding::Direct => "Direct",
                                maps::AxisEncoding::Add => "Add deltas",
                                maps::AxisEncoding::Subtract => "Subtract deltas",
                            };
                            ui.label(format!("0x{} · {order} · {} spare bytes · {encoding}", axis.address, axis.stride));
                        } else {
                            ui.label("Stored inside the map");
                        }
                        ui.label(format!("{}{}", axis.storage.label(), if axis.signed { " signed" } else { "" }));
                        if axis.formula_shown.is_empty() {
                            ui.label(format!("stored × {} + {}", axis.factor, axis.offset));
                        } else {
                            ui.label(&axis.formula_shown);
                            if !axis.formula_stored.is_empty() {
                                ui.label(format!("To stored  {}", axis.formula_stored));
                            }
                        }
                    }
                }
                source_details(ui, axis.source_metadata.as_deref());
            }
            Tab::Texts => {
                if let Some(id) = &map.value_table {
                    ui.label(format!("Shared value table  {id}"));
                }
                ui.label(&self.texts);
            }
            Tab::Comment => {
                ui.label(&map.comment);
                source_details(ui, map.source_metadata.as_deref());
            }
        }
    }

    fn fields(&mut self, ui: &mut Ui, cursor: usize, user_packs: &[(String, String)], new_pack_name: &str) {
        match self.tab {
            Tab::Map => self.map_tab(ui, cursor, user_packs, new_pack_name),
            Tab::X => axis_fields(ui, &mut self.x, "X axis", "columns"),
            Tab::Y => axis_fields(ui, &mut self.y, "Y axis", "rows"),
            Tab::Texts => {
                if let Some(id) = &self.value_table {
                    let name = self
                        .tables
                        .iter()
                        .find(|(i, _)| i == id)
                        .map_or(id.clone(), |(_, n)| if n.is_empty() { id.clone() } else { n.clone() });
                    ui.weak(format!("This map takes its texts from the shared table \"{name}\" (see Conversion, bounds, display and editing). Its own texts below are not used."));
                }
                ui.weak("Stored numbers shown as text, one a line: 0 = Off. A text can be typed in place of its number.");
                ui.add(
                    egui::TextEdit::multiline(&mut self.texts)
                        .id(egui::Id::unique("map-form-texts"))
                        .hint_text("0 = Off\n1 = On")
                        .desired_rows(8)
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(ui.label("Number to text").id);
                if let Err(e) = maps::parse_value_texts(&self.texts) {
                    ui.colored_label(crate::theme::pal().warning(), e);
                }
            }
            Tab::Comment => {
                ui.add(
                    egui::TextEdit::multiline(&mut self.comment)
                        .id(egui::Id::unique("map-form-comment"))
                        .hint_text("Notes on this map")
                        .desired_rows(8)
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(ui.label("Comment").id);
                source_details(ui, self.base.source_metadata.as_deref());
            }
            Tab::Tools => {
                let w = self.wizard.get_or_insert_with(Default::default);
                dialog::heading(ui, "Factor and offset from two points");
                if let Some((factor, offset)) = two_point_fields(ui, w, &self.unit) {
                    self.factor = factor;
                    self.offset = offset;
                    self.pre_offset = 0.0;
                    self.reciprocal = false;
                    (self.formula_shown, self.formula_stored) = (String::new(), String::new());
                    self.wizard = None;
                    self.tab = Tab::Map;
                }
                ui.add_space(8.0);
                if let Some((factor, offset)) = self.examples.show(ui, &self.unit) {
                    (self.factor, self.offset, self.pre_offset, self.reciprocal) = (factor, offset, 0.0, false);
                    self.formula_shown.clear();
                    self.formula_stored.clear();
                    self.tab = Tab::Map;
                }
                ui.add_space(8.0);
                if let Some(s) = reciprocal_fields(ui, &mut self.reciprocal_points, &self.unit) {
                    (self.factor, self.offset, self.pre_offset, self.reciprocal) = (s.factor, s.offset, s.pre_offset, true);
                    self.formula_shown.clear();
                    self.formula_stored.clear();
                    self.tab = Tab::Map;
                }
                dialog::heading(ui, "Conversion from a formula f(x)");
                if let Some(s) = formula_fields(ui, &mut self.formula, &self.unit) {
                    (self.factor, self.offset, self.pre_offset, self.reciprocal) = (s.factor, s.offset, s.pre_offset, s.reciprocal);
                    (self.formula_shown, self.formula_stored) = (String::new(), String::new());
                    self.formula.clear();
                    self.tab = Tab::Map;
                } else if !self.formula.trim().is_empty() && Formula::new(self.formula.trim(), None).check().is_ok() {
                    // Not a straight line or reciprocal: it can still be the map's formula.
                    if ui
                        .button("Use as the map's formula")
                        .on_hover_text("Keep the formula itself; the factor and offset become the nearest line")
                        .clicked()
                    {
                        self.formula_shown = self.formula.trim().to_string();
                        self.formula_stored.clear();
                        self.formula.clear();
                        self.tab = Tab::Map;
                    }
                }
            }
        }
    }

    /// Name, place, size, type and conversion: one tight grid, labels on the left.
    fn map_tab(&mut self, ui: &mut Ui, cursor: usize, user_packs: &[(String, String)], new_pack_name: &str) {
        let wide = (ui.available_width() - 124.).max(300.);
        egui::Grid::new("map-main").num_columns(2).spacing([12., 5.]).show(ui, |ui| {
            let l = ui.label("Name");
            let r = ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(wide)).labelled_by(l.id);
            if self.first_frame {
                r.request_focus();
                self.first_frame = false;
            }
            ui.end_row();
            let l = ui.label("Description");
            ui.add(egui::TextEdit::singleline(&mut self.description).desired_width(wide)).labelled_by(l.id);
            ui.end_row();
            let l = ui.label("Unit");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.unit).desired_width(70.0)).labelled_by(l.id);
                let i = ui.label("ID");
                ui.add(egui::TextEdit::singleline(&mut self.symbol).hint_text("e.g. KFMIRL").desired_width(wide - 104.0).font(egui::TextStyle::Monospace))
                    .labelled_by(i.id)
                    .on_hover_text("The short identifier the map is known by. The project also keeps its own fixed ID, which never changes.");
            });
            ui.end_row();
            let l = ui.label("Folder");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.folder).hint_text("e.g. Boost/Limits").desired_width(130.0)).labelled_by(l.id);
                if self.editing.is_none() {
                    let k = ui.label("Pack");
                    let current = self.pack.as_ref().and_then(|id| user_packs.iter().find(|(p, _)| p == id)).map_or(new_pack_name, |(_, n)| n.as_str());
                    egui::ComboBox::from_id_salt("map-form-pack")
                        .selected_text(current)
                        .width(110.0)
                        .show_ui(ui, |ui| {
                            if !user_packs.iter().any(|(_, name)| name == new_pack_name) {
                                ui.selectable_value(&mut self.pack, None, new_pack_name);
                            }
                            for (id, name) in user_packs {
                                ui.selectable_value(&mut self.pack, Some(id.clone()), name);
                            }
                        })
                        .response
                        .labelled_by(k.id);
                }
            });
            ui.end_row();

            dialog::heading(ui, "Storage");
            ui.end_row();
            let l = ui.label("Start address");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.address).desired_width(90.0).font(egui::TextStyle::Monospace)).labelled_by(l.id);
                if ui.button("From cursor").on_hover_text(format!("{cursor:X}")).clicked() {
                    self.address = format!("{cursor:X}");
                }
            });
            ui.end_row();
            let l = ui.label("Columns × rows");
            ui.horizontal(|ui| {
                // Either side may be large (a 512-point curve); the total is checked on saving.
                let most = maps::MAX_CELLS as u32;
                ui.add(crate::spin::Spin::new(&mut self.columns).range(1..=most)).labelled_by(l.id);
                let x = ui.label("×");
                ui.add(crate::spin::Spin::new(&mut self.rows).range(1..=most)).labelled_by(x.id);
                ui.weak(match (self.columns, self.rows) {
                    (1, 1) => "a value".to_string(),
                    (_, 1) | (1, _) => "a curve".to_string(),
                    _ => format!("a table, {} cells", self.columns * self.rows),
                });
            });
            ui.end_row();
            if self.editing.is_none() {
                ui.label("");
                self.found_and_common(ui);
                ui.end_row();
            }
            let l = ui.label("Data");
            ui.horizontal(|ui| {
                storage_picker(ui, egui::ComboBox::from_id_salt("map-form-storage").width(110.0), &mut self.storage, Some(&mut self.signed))
                    .labelled_by(l.id);
                ui.checkbox(&mut self.column_major, "by columns").on_hover_text("Stored column after column, not row after row");
            });
            ui.end_row();
            ui.label("Spare bytes");
            ui.horizontal(|ui| {
                let c = ui.label("after each cell");
                ui.add(crate::spin::Spin::new(&mut self.cell_stride).range(0..=0xFFFF)).labelled_by(c.id);
                let r = ui.label(if self.column_major { "after each column" } else { "after each row" });
                ui.add(crate::spin::Spin::new(&mut self.row_stride).range(0..=0xFFFF)).labelled_by(r.id).on_hover_text(
                    "Bytes after a row's last cell (and its own spare bytes) before the next row starts. An axis inside the map sits in these.",
                );
            });
            ui.end_row();
            let l = ui.label("Bit field");
            ui.horizontal(|ui| {
                let bits = self.storage.width() as u8 * 8;
                ui.add_enabled(!self.storage.is_float(), egui::Checkbox::new(&mut self.bit_field, "only some bits"))
                    .labelled_by(l.id)
                    .on_hover_text("Each value is a few bits of its cell; changing it leaves the other bits alone");
                if self.bit_field && !self.storage.is_float() {
                    let f = ui.label("from bit");
                    ui.add(crate::spin::Spin::new(&mut self.bit_offset).range(0..=bits - 1)).labelled_by(f.id);
                    let w = ui.label("bits");
                    ui.add(crate::spin::Spin::new(&mut self.bit_width).range(1..=bits)).labelled_by(w.id);
                }
            });
            ui.end_row();
            dialog::heading(ui, "Conversion");
            ui.end_row();
            let l = ui.label("Value");
            ui.horizontal(|ui| {
                ui.label("stored ×");
                ui.add(crate::spin::Spin::new(&mut self.factor).step(0.001).max_decimals(10)).labelled_by(l.id);
                let p = ui.label("+");
                ui.add(crate::spin::Spin::new(&mut self.offset).step(1.0).max_decimals(8)).labelled_by(p.id);
                if ui.small_button("Two points…").on_hover_text("Fit a line from two or more examples, a reciprocal from three, or use a formula").clicked() {
                    self.tab = Tab::Tools;
                }
            });
            ui.end_row();
            let l = ui.label("Decimals");
            ui.horizontal(|ui| {
                let mut fixed = self.precision.is_some();
                if ui.checkbox(&mut fixed, "fixed").labelled_by(l.id).changed() {
                    self.precision = fixed.then_some(2);
                }
                if let Some(p) = &mut self.precision {
                    let d = ui.label("digits");
                    ui.add(crate::spin::Spin::new(p).range(0..=8)).labelled_by(d.id);
                } else {
                    ui.weak("from the factor");
                }
            });
            ui.end_row();
        });
        self.more_fields(ui);
    }

    /// The rest of DEF-6, folded away unless the map uses any of it: a leading
    /// offset and reciprocal conversion, bounds, and transposed or mirrored display.
    fn more_fields(&mut self, ui: &mut Ui) {
        let used = self.pre_offset != 0.0
            || self.reciprocal
            || !self.formula_shown.trim().is_empty()
            || self.value_table.is_some()
            || !self.inputs.is_empty()
            || !self.bound_min.trim().is_empty()
            || !self.bound_max.trim().is_empty()
            || self.transpose
            || self.mirror_x
            || self.mirror_y
            || self.rows_reversed
            || self.read_only
            || !self.step.trim().is_empty()
            || !self.coarse_steps.trim().is_empty();
        egui::CollapsingHeader::new("Conversion, bounds, display and editing")
            .id_salt("map-form-more")
            .default_open(used)
            .show(ui, |ui| {
                egui::Grid::new("map-more").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    let l = ui.label("Before ×");
                    ui.horizontal(|ui| {
                        ui.label("stored +");
                        ui.add(crate::spin::Spin::new(&mut self.pre_offset).step(1.0).max_decimals(8))
                            .labelled_by(l.id)
                            .on_hover_text("A leading offset, added to the stored number before the factor");
                        ui.checkbox(&mut self.reciprocal, "reciprocal").on_hover_text("factor ÷ (stored + leading offset) + offset, e.g. a period shown as rpm");
                    });
                    ui.end_row();
                    ui.label("");
                    {
                        let mut probe = MapDef::new("", "", 0, 1, 1, self.storage);
                        (probe.factor, probe.offset, probe.pre_offset, probe.reciprocal) = (self.factor, self.offset, self.pre_offset, self.reciprocal);
                        ui.weak(format!("value = {}", probe.formula_text()));
                    }
                    ui.end_row();
                    let l = ui.label("Formula");
                    ui.horizontal(|ui| {
                        ui.label("shown =");
                        ui.add(egui::TextEdit::singleline(&mut self.formula_shown).hint_text("e.g. x * x / 100 + 3").desired_width(220.0).font(egui::TextStyle::Monospace))
                            .labelled_by(l.id)
                            .on_hover_text("The shown value from the stored number x, for a conversion that is not a factor and offset. Empty: use the factor and offset.");
                    });
                    ui.end_row();
                    let l = ui.label("To stored");
                    ui.horizontal(|ui| {
                        ui.label("stored =");
                        ui.add(egui::TextEdit::singleline(&mut self.formula_stored).hint_text("optional, from the shown value y").desired_width(220.0).font(egui::TextStyle::Monospace))
                            .labelled_by(l.id)
                            .on_hover_text("The way back, from a typed value y to the stored number. Without it the formula must rise or fall steadily for the map to be editable.");
                    });
                    ui.end_row();
                    if !self.formula_shown.trim().is_empty() || !self.formula_stored.trim().is_empty() {
                        let mut probe = MapDef::new("", "", 0, 1, 1, self.storage);
                        probe.signed = self.signed && !self.storage.is_float();
                        probe.bits = (self.bit_field && !self.storage.is_float()).then_some(BitField { offset: self.bit_offset, width: self.bit_width });
                        formula_feedback(ui, &mut self.note, &self.formula_shown, &self.formula_stored, probe.domain());
                    }
                    ui.label("Other scales");
                    ui.vertical(|ui| {
                        self.scale_draft.show(ui, &mut self.base);
                    });
                    ui.end_row();
                    if !self.tables.is_empty() || self.value_table.is_some() {
                        let l = ui.label("Texts from");
                        value_table_picker(
                            ui,
                            egui::ComboBox::from_id_salt("map-form-table"),
                            &mut self.value_table,
                            self.tables.iter().map(|(id, name)| (id.as_str(), name.as_str())),
                            "none (the Texts tab)",
                        )
                            .labelled_by(l.id)
                            .on_hover_text("A table of the pack, shared with other maps, naming the stored numbers");
                        ui.end_row();
                    }
                    if !self.symbols.is_empty() || !self.inputs.is_empty() {
                        for (label, slot) in [("X input", &mut self.inputs.x), ("Y input", &mut self.inputs.y), ("Output", &mut self.inputs.output)] {
                            let l = ui.label(label);
                            let current = slot.as_ref().map_or("none".to_string(), |id| self.symbols.iter().find(|(i, _)| i == id).map_or(format!("{id} (not in this pack)"), |(_, n)| n.clone()));
                            egui::ComboBox::from_id_salt(("map-form-input", label))
                                .selected_text(current)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(slot, None, "none");
                                    for (id, name) in &self.symbols {
                                        ui.selectable_value(slot, Some(id.clone()), name.as_str());
                                    }
                                })
                                .response
                                .labelled_by(l.id)
                                .on_hover_text("A symbol of the pack that feeds this map. Shown with the map; nothing is calculated from it");
                            ui.end_row();
                        }
                    }
                    let l = ui.label("Bounds");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.bound_min).hint_text("lowest").desired_width(70.0)).labelled_by(l.id);
                        let t = ui.label("to");
                        ui.add(egui::TextEdit::singleline(&mut self.bound_max).hint_text("highest").desired_width(70.0)).labelled_by(t.id);
                        ui.weak("edits past these are refused").on_hover_text("Leave a side empty for no bound. Restoring the original is always allowed.");
                    });
                    ui.end_row();
                    let l = ui.label("Shown");
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.transpose, "transposed")
                            .labelled_by(l.id)
                            .on_hover_text("Rows and columns swapped: columns × rows is the size as shown");
                        ui.checkbox(&mut self.mirror_x, "columns reversed").on_hover_text("The last stored column shown first (an X axis from memory reads backwards too)");
                    });
                    ui.end_row();
                    ui.label("Rows");
                    ui.vertical(|ui| {
                        ui.checkbox(&mut self.mirror_y, "Mirror display with Y axis")
                            .on_hover_text("Show the last row first and reverse Y breakpoints read from memory.");
                        ui.checkbox(&mut self.rows_reversed, "Reverse stored rows only")
                            .on_hover_text("Read and write the last stored row first. The axis order stays the same. When transposed, this reverses the displayed columns.");
                    });
                    ui.end_row();
                    let l = ui.label("Step");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.step).hint_text("1 count").desired_width(70.0))
                            .labelled_by(l.id)
                            .on_hover_text("What + and - add to the shown value in the map window. Empty: one stored count.");
                        let t = ui.label("Ctrl takes");
                        ui.add(egui::TextEdit::singleline(&mut self.coarse_steps).hint_text(maps::COARSE_STEPS.to_string()).desired_width(40.0))
                            .labelled_by(t.id)
                            .on_hover_text("How many steps Ctrl with + or - takes at once");
                        ui.label("steps");
                    });
                    ui.end_row();
                    let l = ui.label("Editing");
                    ui.checkbox(&mut self.read_only, "read-only")
                        .labelled_by(l.id)
                        .on_hover_text("The map window refuses edits to this map; restoring the original stays allowed. The hex view is not affected.");
                    ui.end_row();
                });
            });
    }

    /// Explicit recognition and manual dimension presets.
    fn found_and_common(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            if ui.button("Recognise at cursor…").on_hover_text("Review online scan options before sending the file.").clicked() {
                self.recognise = true;
            }
            ui.horizontal_wrapped(|ui| {
                ui.weak("Common:");
                for maps::GridSize { columns, rows } in maps::COMMON_SIZES {
                    if ui.selectable_label((self.columns, self.rows) == (columns, rows), format!("{columns}×{rows}")).clicked() {
                        (self.columns, self.rows) = (columns, rows);
                    }
                }
            });
        });
    }

    /// The values the map would show, its bytes and its overlaps.
    fn preview(&self, ui: &mut Ui, grid: &HexGrid, others: &[(&str, &MapDef)], source: bool) {
        let definition = if source { Ok(self.base.clone()) } else { self.map() };
        let m = match definition.and_then(|m| m.validate(grid.image.len()).map(|_| m)) {
            Ok(m) => m,
            Err(e) => {
                if self.error.as_ref() != Some(&e) {
                    ui.colored_label(crate::theme::pal().warning(), e);
                }
                return;
            }
        };
        let e = m.extent();
        let cells = if m.cells() == 1 { "cell" } else { "cells" };
        let bytes = if e.len() == 1 { "byte" } else { "bytes" };
        let mut line = format!("{:08X}–{:08X}  ·  {} {cells}  ·  {} {bytes}", e.start, e.end - 1, m.cells(), e.len());
        if !m.is_contiguous() {
            line.push_str(&format!("  ·  rows every {} bytes", m.line_step()));
        }
        if let Some(b) = m.bits {
            line.push_str(&format!("  ·  {}", b.label()));
        }
        if self.selected > 0 && self.selected != m.cells() {
            line.push_str(&format!("  ·  the selection had {} cells", self.selected));
        }
        ui.monospace(line);
        for (pack, other) in others {
            if Some(&other.map_id) == self.editing.as_ref() {
                continue;
            }
            if let Some(r) = maps::overlap(&m, other) {
                ui.colored_label(
                    crate::theme::pal().warning(),
                    format!("Overlaps \"{}\" ({pack}) at {:X}–{:X}", other.name, r.start, r.end - 1),
                );
            }
        }
        let value = |r: usize, c: usize| m.value_at(&grid.image, r, c);
        let (rows, cols) = (m.rows as usize, m.columns as usize);
        let dark = ui.visuals().dark_mode;
        if rows == 1 && cols == 1 {
            // A scalar has no line to draw. Show its value in the map's own units.
            if let Some(raw) = m.raw_at(&grid.image, 0, 0) {
                dialog::heading(ui, &format!("{} {}", m.format_value(raw), m.unit));
            }
        } else if rows == 1 || cols == 1 {
            // A curve: its line.
            let n = rows.max(cols);
            let vals: Vec<Option<f64>> = (0..n).map(|i| if rows == 1 { value(0, i) } else { value(i, 0) }).collect();
            let (lo, hi) = vals.iter().flatten().fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().min(480.0), 90.0), Sense::hover());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
            let span = if hi > lo { hi - lo } else { 1.0 };
            let pts: Vec<Pos2> = vals
                .iter()
                .enumerate()
                .filter_map(|(i, v)| {
                    let v = (*v)?;
                    let x = rect.left() + 4.0 + i as f32 / (n.max(2) - 1) as f32 * (rect.width() - 8.0);
                    Some(Pos2::new(x, rect.bottom() - 4.0 - ((v - lo) / span) as f32 * (rect.height() - 8.0)))
                })
                .collect();
            painter.add(Shape::line(pts, Stroke::new(1.8, crate::theme::pal().measurement())));
            if lo <= hi {
                ui.weak(format!("{} to {} {}", m.format_value(edit_raw(&m, lo)), m.format_value(edit_raw(&m, hi)), m.unit));
            }
        } else {
            // A table: its first rows and columns, coloured low to high.
            let (rs, cs) = (rows.min(10), cols.min(16));
            let vals: Vec<Option<f64>> = (0..rs).flat_map(|r| (0..cs).map(move |c| (r, c))).map(|(r, c)| value(r, c)).collect();
            let (lo, hi) = vals.iter().flatten().fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
            let cell = Vec2::new((ui.available_width() / cs as f32).clamp(4., 30.), 14.);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(cell.x * cs as f32, cell.y * rs as f32), Sense::hover());
            let painter = ui.painter_at(rect);
            for r in 0..rs {
                for c in 0..cs {
                    let at = Rect::from_min_size(rect.min + Vec2::new(c as f32 * cell.x, r as f32 * cell.y), cell);
                    if let Some(v) = vals[r * cs + c] {
                        let t = if hi > lo { ((v - lo) / (hi - lo)) as f32 } else { 0.5 };
                        painter.rect_filled(at.shrink(0.5), 0.0, crate::maps_ui::heat(t, dark).gamma_multiply(2.0));
                    }
                }
            }
            if rs < rows || cs < cols {
                ui.weak(format!("first {cs} × {rs} shown"));
            }
        }
    }
}

/// The raw cell for a shown value (for the preview's range text).
fn edit_raw(m: &MapDef, v: f64) -> u32 {
    m.raw_for(v).0
}

/// The two-point scaling wizard (MAP-11). Returns the factor and offset when
/// the user takes them, after seeing what a third stored number would show.
pub fn two_point_fields(ui: &mut Ui, w: &mut [String; 5], unit: &str) -> Option<(f64, f64)> {
    let mut take = None;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.weak("Two stored numbers and the values they stand for, e.g. 0 is -40 °C and 200 is 60 °C.");
        egui::Grid::new("two-point").num_columns(3).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("");
            ui.weak("stored");
            ui.weak("value");
            ui.end_row();
            for (k, label) in ["First point", "Second point"].into_iter().enumerate() {
                let l = ui.label(label);
                let [a, b] = w.get_disjoint_mut([k * 2, k * 2 + 1]).expect("distinct");
                ui.add(egui::TextEdit::singleline(a).desired_width(80.0)).labelled_by(l.id);
                ui.add(egui::TextEdit::singleline(b).desired_width(80.0)).labelled_by(l.id);
                ui.end_row();
            }
            let l = ui.label("Test stored");
            ui.add(egui::TextEdit::singleline(&mut w[4]).desired_width(80.0)).labelled_by(l.id);
            ui.end_row();
        });
        let num = |t: &str| t.trim().replace(',', ".").parse::<f64>().ok();
        let (Some(a), Some(va), Some(b), Some(vb)) = (num(&w[0]), num(&w[1]), num(&w[2]), num(&w[3])) else {
            ui.weak("Fill in both points.");
            return;
        };
        match maps::two_point(a, va, b, vb) {
            Ok((factor, offset)) => {
                ui.monospace(format!("value = stored × {factor} + {offset}"));
                match num(&w[4]) {
                    Some(t) => {
                        ui.monospace(format!("stored {t} shows {} {unit}", factor * t + offset));
                        if ui.button("Use this factor and offset").clicked() {
                            take = Some((factor, offset));
                        }
                    }
                    None => {
                        ui.weak("Type a third stored number to check it before using it.");
                    }
                }
            }
            Err(e) => {
                ui.colored_label(crate::theme::pal().warning(), e);
            }
        }
    });
    take
}

/// The f(x) tool: a formula of the stored number x, the
/// conversion it comes to, and a check value, before it is used.
pub fn formula_fields(ui: &mut Ui, formula: &mut String, unit: &str) -> Option<maps::Scaling> {
    let mut take = None;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.weak("A formula of x, the stored number: e.g. x * 0.75 - 48, (x + 10) / 4 or 6000000 / x.");
        let l = ui.label("f(x) =");
        ui.add(egui::TextEdit::singleline(formula).desired_width(260.0).font(egui::TextStyle::Monospace)).labelled_by(l.id);
        if formula.trim().is_empty() {
            return;
        }
        match maps::scaling_from_formula(formula) {
            Ok(s) => {
                let mut probe = MapDef::new("", "", 0, 1, 1, DataMode::U16HiLo);
                (probe.factor, probe.offset, probe.pre_offset, probe.reciprocal) = (s.factor, s.offset, s.pre_offset, s.reciprocal);
                ui.monospace(format!("value = {}", probe.formula_text()));
                if let Ok(v) = maps::eval_formula(formula, 100.0) {
                    ui.monospace(format!("stored 100 shows {v} {unit}"));
                }
                if ui.button("Use this conversion").clicked() {
                    take = Some(s);
                }
            }
            Err(e) => {
                ui.colored_label(crate::theme::pal().warning(), e);
            }
        }
    });
    take
}

fn source_details(ui: &mut Ui, info: Option<&maps::SourceMetadata>) {
    let Some(info) = info else { return };
    ui.collapsing("Source metadata", |ui| {
        if !info.symbol.is_empty() {
            ui.label(format!("Symbol  {}", info.symbol));
        }
        if !info.channel_id.is_empty() {
            ui.label(format!("Logger channel  {}  {}", info.source, info.channel_id));
        }
        if !info.scales.is_empty() {
            ui.weak("Original scales for reference only");
            for scale in &info.scales {
                ui.label(format!("{} ({})   {}   {}", scale.name, scale.category, scale.expression, scale.unit));
                if !scale.inverse.is_empty() {
                    ui.weak(format!("Inverse  {}", scale.inverse));
                }
            }
        }
    });
}

fn axis_fields(ui: &mut Ui, axis: &mut AxisForm, label: &str, along: &str) {
    source_details(ui, axis.source_metadata.as_deref());
    ui.weak(format!("The breakpoints along the {along}."));
    egui::Grid::new(("map-axis", label)).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        let l = ui.label("Breakpoints");
        ui.horizontal(|ui| {
            for (kind, text, tip) in [
                (AxisKind::Index, "Counted", "0, 1, 2, …"),
                (AxisKind::Fixed, "Typed in", "Values you type"),
                (AxisKind::Memory, "From memory", "Read from the file, like the map"),
                (
                    AxisKind::InRow,
                    "Inside the map",
                    "Each breakpoint stored just before its row's values (Denso); the row's spare bytes hold it",
                ),
            ] {
                ui.selectable_value(&mut axis.kind, kind, text).labelled_by(l.id).on_hover_text(tip);
            }
        });
        ui.end_row();
        let l = ui.label("Name");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut axis.name).desired_width(160.0)).labelled_by(l.id);
            let u = ui.label("unit");
            ui.add(egui::TextEdit::singleline(&mut axis.unit).desired_width(70.0)).labelled_by(u.id);
        });
        ui.end_row();
        match axis.kind {
            AxisKind::Index => {}
            AxisKind::Fixed => {
                let l = ui.label("Values");
                ui.add(egui::TextEdit::singleline(&mut axis.values).hint_text("e.g. 800 1200 1600 2000").desired_width(300.0))
                    .labelled_by(l.id);
                ui.end_row();
            }
            AxisKind::Memory | AxisKind::InRow => {
                let in_row = axis.kind == AxisKind::InRow;
                if !in_row {
                    let label = ui.label("Spare bytes");
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut axis.stride).range(0..=65535)).labelled_by(label.id);
                        ui.checkbox(&mut axis.backwards, "Read breakpoints backwards");
                    });
                    ui.end_row();
                    ui.label("Encoding").on_hover_text(
                        "The first word is absolute. Add or subtract each following word in address order, then apply scaling.",
                    );
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut axis.encoding, maps::AxisEncoding::Direct, "Direct");
                        ui.selectable_value(&mut axis.encoding, maps::AxisEncoding::Add, "Add deltas");
                        ui.selectable_value(&mut axis.encoding, maps::AxisEncoding::Subtract, "Subtract deltas");
                    });
                    ui.end_row();
                }
                let l = ui.label(if in_row { "Stored as" } else { "Address" });
                ui.horizontal(|ui| {
                    if !in_row {
                        ui.add(egui::TextEdit::singleline(&mut axis.address).desired_width(100.0).font(egui::TextStyle::Monospace))
                            .labelled_by(l.id);
                    }
                    storage_picker(
                        ui,
                        egui::ComboBox::from_id_salt(("map-axis-storage", label)),
                        &mut axis.storage,
                        Some(&mut axis.signed),
                    )
                    .labelled_by(l.id);
                });
                ui.end_row();
                if in_row {
                    ui.label("");
                    ui.weak(format!("Just before the first value of each of the {along}."));
                    ui.end_row();
                }
                let l = ui.label("Value");
                ui.horizontal(|ui| {
                    ui.label("stored ×");
                    ui.add(crate::spin::Spin::new(&mut axis.factor).step(0.001).max_decimals(10)).labelled_by(l.id);
                    let p = ui.label("+");
                    ui.add(crate::spin::Spin::new(&mut axis.offset).step(1.0).max_decimals(8)).labelled_by(p.id);
                });
                ui.end_row();
                let l = ui.label("Formula");
                ui.horizontal(|ui| {
                    ui.label("shown =");
                    ui.add(
                        egui::TextEdit::singleline(&mut axis.formula_shown)
                            .hint_text("optional, of x")
                            .desired_width(130.0)
                            .font(egui::TextStyle::Monospace),
                    )
                    .labelled_by(l.id);
                    ui.label("stored =");
                    ui.add(
                        egui::TextEdit::singleline(&mut axis.formula_stored)
                            .hint_text("optional, of y")
                            .desired_width(130.0)
                            .font(egui::TextStyle::Monospace),
                    );
                });
                ui.end_row();
                let domain = if axis.storage.is_float() {
                    Domain::F32
                } else {
                    let (lo, hi) = if axis.signed { axis.storage.int_range(true) } else { axis.storage.int_range(false) };
                    Domain::Int { lo, hi }
                };
                formula_feedback(ui, &mut axis.note, &axis.formula_shown, &axis.formula_stored, domain);
            }
        }
    });
}

/// Edited on the form's private definition. Cancel discards all changes.
#[derive(Default, Clone)]
struct ScaleDraft {
    name: String,
    unit: String,
    shown: String,
    stored: String,
    read_only: bool,
    problem: Option<String>,
}

impl ScaleDraft {
    fn add(&self, map: &mut MapDef) -> Result<(), String> {
        let name = self.name.trim();
        if self.shown.trim().is_empty() || name.is_empty() {
            return Err("Enter a name and a formula of x.".into());
        }
        let inverse = self.stored.trim();
        let scale = maps::NamedScale {
            name: name.into(),
            unit: self.unit.trim().into(),
            formula: Formula::new(self.shown.trim(), (!inverse.is_empty()).then(|| inverse.into())),
            read_only: self.read_only,
            precision: None,
            bounds: Default::default(),
        };
        let mut probe = map.clone();
        probe.scales.push(scale);
        probe.in_scale(name)?;
        map.scales = probe.scales;
        Ok(())
    }

    fn show(&mut self, ui: &mut Ui, map: &mut MapDef) {
        ui.collapsing(format!("Named scales ({})", map.scales.len()), |ui| {
            if let Some(source) = map.source_metadata.as_deref().filter(|m| !m.scales.is_empty()) {
                ui.weak("Review the source expression and its units before adding a conversion.");
                for scale in &source.scales {
                    if ui.small_button(format!("Review {} · {}", scale.name, scale.unit)).clicked() {
                        self.name.clone_from(&scale.name);
                        self.unit.clone_from(&scale.unit);
                        self.shown.clone_from(&scale.expression);
                        self.stored.clone_from(&scale.inverse);
                        self.read_only = true;
                        self.problem = None;
                    }
                }
            }
            map.scales.retain(|s| {
                ui.horizontal(|ui| {
                    ui.label(format!("{} · {} {}", s.name, s.formula.to_shown(), s.unit));
                    !ui.small_button("Remove").clicked()
                })
                .inner
            });
            for (label, field) in [
                ("Scale name", &mut self.name),
                ("Unit", &mut self.unit),
                ("Shown from x", &mut self.shown),
                ("Stored from y (optional)", &mut self.stored),
            ] {
                ui.horizontal(|ui| {
                    let caption = ui.label(label);
                    ui.add(egui::TextEdit::singleline(field).desired_width(150.)).labelled_by(caption.id);
                });
            }
            ui.checkbox(&mut self.read_only, "Display only");
            if ui.button("Add scale").clicked() {
                match self.add(map) {
                    Ok(()) => *self = Self::default(),
                    Err(e) => self.problem = Some(e),
                }
            }
            if let Some(e) = &self.problem {
                ui.label(e);
            }
        });
    }
}

mod examples;

#[cfg(test)]
mod tests;

pub(super) fn reciprocal_fields(ui: &mut Ui, fields: &mut [String; 7], unit: &str) -> Option<maps::Scaling> {
    let mut take = None;
    egui::CollapsingHeader::new("Reciprocal from three points").show(ui, |ui| {
        ui.weak("Enter three stored numbers and their values, then test another stored number.");
        egui::Grid::new("reciprocal-fit").num_columns(3).show(ui, |ui| {
            for i in 0..3 {
                ui.label(format!("Point {}", i + 1));
                for (j, name) in ["Stored", "Value"].into_iter().enumerate() {
                    let label = format!("{name} {}", i + 1);
                    let text = egui::TextEdit::singleline(&mut fields[i * 2 + j]).hint_text(&label).desired_width(88.);
                    ui.add(text).widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label.clone()));
                }
                ui.end_row();
            }
            let l = ui.label("Test input");
            ui.add(egui::TextEdit::singleline(&mut fields[6]).desired_width(88.)).labelled_by(l.id);
            ui.end_row();
        });
        let num = |i: usize| fields[i].trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite());
        let mut examples = [(0., 0.); 3];
        for (i, pair) in examples.iter_mut().enumerate() {
            let (Some(x), Some(y)) = (num(i * 2), num(i * 2 + 1)) else {
                ui.weak("Complete all three pairs with finite numbers.");
                return;
            };
            *pair = (x, y);
        }
        match maps::reciprocal_from_points(examples) {
            Ok(scale) => {
                let (f, p, b) = (scale.factor, scale.pre_offset, scale.offset);
                ui.monospace(format!("value = {f} ÷ (stored + {p}) + {b}"));
                let Some(test) = num(6) else {
                    ui.weak("Enter a test input to check the inverse.");
                    return;
                };
                let shown = f / (test + p) + b;
                let reverse = f / (shown - b) - p;
                if !shown.is_finite() || !reverse.is_finite() || (test - reverse).abs() > test.abs().max(1.) * 1e-9 {
                    ui.colored_label(crate::theme::pal().warning(), "The test input has no reliable inverse.");
                    return;
                }
                ui.monospace(format!("stored {test} → {shown} {unit} → {reverse}"));
                if ui.button("Use reciprocal scale").clicked() {
                    take = Some(scale);
                }
            }
            Err(e) => {
                ui.colored_label(crate::theme::pal().warning(), e);
            }
        }
    });
    take
}
