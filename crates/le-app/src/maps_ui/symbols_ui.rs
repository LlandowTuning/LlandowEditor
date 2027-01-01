//! The Map manager's "Symbols" and "Fault tables" tabs.
//!
//! Symbols are named addresses (RAM variables and single values in the file).
//! Fault tables hold fault codes and the settings beside them. Both are part
//! of the pack, so every change here is a pack change: one step in the
//! definitions' undo history, as for value tables. A change to the bytes of the
//! file (a fault table cell, a file symbol's value, "switch off") is an edit
//! like any other: it goes to the hex view's history with `HexGrid::commit` and
//! from there to the project's journal.

use eframe::egui::{self, RichText};
use le_core::faults::{CellChange, CodeFormat, FaultColumn, FaultRole, FaultTable, Hit};
use le_core::maps::Pack;
use le_core::project::Project;
use le_core::symbols::{Symbol, SymbolKind};
use le_core::{DataMode, Image};

use super::MapsUi;
use super::controls::{storage_picker, value_table_picker};
use super::manager::{ROW, cell};
use crate::grid::HexGrid;
use le_ui::dialog;

// ----- symbols --------------------------------------------------------------

#[derive(Clone)]
struct SymbolForm {
    name: String,
    description: String,
    kind: SymbolKind,
    address: String,
    storage: DataMode,
    signed: bool,
    factor: String,
    offset: String,
    unit: String,
    precision: String,
    value_table: Option<String>,
}

impl Default for SymbolForm {
    fn default() -> Self {
        SymbolForm {
            name: String::new(),
            description: String::new(),
            kind: SymbolKind::Ram,
            address: String::new(),
            storage: DataMode::U16HiLo,
            signed: false,
            factor: "1".into(),
            offset: "0".into(),
            unit: String::new(),
            precision: String::new(),
            value_table: None,
        }
    }
}

fn parse_hex(text: &str) -> Result<u64, String> {
    let t = text.trim();
    let digits = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).or_else(|| t.strip_prefix('$')).unwrap_or(t);
    u64::from_str_radix(digits, 16).map_err(|_| format!("\"{t}\" is not an address (hex)"))
}

fn parse_number(text: &str, what: &str) -> Result<f64, String> {
    text.trim().replace(',', ".").parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| format!("{what} is not a number"))
}

impl SymbolForm {
    fn of(s: &Symbol) -> SymbolForm {
        SymbolForm {
            name: s.name.clone(),
            description: s.description.clone(),
            kind: s.kind,
            address: match s.kind {
                SymbolKind::Ram => s.cpu_address.map(|a| format!("{a:X}")),
                SymbolKind::File => s.address.map(|a| format!("{a:X}")),
            }
            .unwrap_or_default(),
            storage: s.storage,
            signed: s.signed,
            factor: format!("{}", s.factor),
            offset: format!("{}", s.offset),
            unit: s.unit.clone(),
            precision: s.precision.map(|p| p.to_string()).unwrap_or_default(),
            value_table: s.value_table.clone(),
        }
    }

    /// The symbol this form describes, on top of `base` (what the form does not show is kept).
    fn apply(&self, base: &Symbol, element: &str) -> Result<Symbol, String> {
        let mut s = base.clone();
        s.name = self.name.trim().to_string();
        s.description = self.description.trim().to_string();
        s.kind = self.kind;
        let at = parse_hex(&self.address)?;
        match self.kind {
            SymbolKind::Ram => {
                (s.cpu_address, s.address) = (Some(at), None);
                s.element_id.clear();
            }
            SymbolKind::File => {
                (s.cpu_address, s.address) = (None, Some(at));
                if s.element_id.is_empty() {
                    s.element_id = element.to_string();
                }
            }
        }
        s.storage = self.storage;
        s.signed = self.signed && !self.storage.is_float();
        if s.formula.is_none() {
            s.factor = parse_number(&self.factor, "the factor")?;
            s.offset = parse_number(&self.offset, "the offset")?;
        }
        s.unit = self.unit.trim().to_string();
        s.precision = match self.precision.trim() {
            "" => None,
            p => Some(p.parse::<u8>().ok().filter(|p| *p <= 9).ok_or("the digits after the point are 0 to 9")?),
        };
        s.value_table = self.value_table.clone();
        if s.bits.is_some() && self.storage != base.storage {
            s.bits = None;
        }
        s.sync_linear_fit();
        s.validate()?;
        Ok(s)
    }
}

#[derive(Default)]
pub struct SymbolsState {
    filter: String,
    picked: Option<String>,
    creating: bool,
    form: SymbolForm,
    form_for: Option<(String, Option<String>, u64)>,
    dirty: bool,
    /// The value typed for a file symbol.
    value: String,
}

pub(super) enum SymAct {
    New,
    Save,
    Remove(String),
    GoTo(String),
    SetValue(String),
}

pub(super) fn symbols_tab(
    ui: &mut egui::Ui,
    st: &mut SymbolsState,
    p: &Pack,
    image: &Image,
    project: &Project,
    generation: u64,
    act: &mut Option<SymAct>,
) {
    let element = &project.active_element().element_id;
    let writable = project.is_writable() && !p.is_source();
    if !writable {
        st.creating = false;
    }
    let shown = symbol_filter(ui, st, p, writable, act);
    symbol_rows(ui, st, p, image, element, &shown);
    let chosen = st.picked.as_deref().and_then(|id| p.symbol(id)).filter(|_| !st.creating);
    if chosen.is_none() && !st.creating {
        if !p.symbols.is_empty() {
            ui.weak(if writable { "Choose a symbol, or make a new one." } else { "Choose a symbol to inspect it." });
        }
        return;
    }
    if writable {
        sync_symbol_form(st, &p.pack_id, chosen, generation);
        let formula = chosen.and_then(|s| s.formula.as_ref()).map(|f| f.to_shown());
        st.dirty |= symbol_fields(ui, &mut st.form, p, formula);
    } else if let Some(s) = chosen {
        ui.strong(format!("{} · {}", s.name, s.id));
        if !s.description.is_empty() {
            ui.label(&s.description);
        }
        let formula = s.formula.as_ref().map_or_else(|| format!("stored × {} + {}", s.factor, s.offset), |f| f.to_shown().to_string());
        ui.label(format!("{formula} {}", s.unit));
        if let Some(table) = &s.value_table {
            ui.label(format!("Shared value table  {table}"));
        }
    }
    let mut users = Vec::new();
    if let Some(s) = chosen {
        users.extend(p.maps.iter().filter(|m| m.inputs.names(&s.id)).map(|m| m.name.as_str()));
        symbol_details(ui, p, s, &users);
        if s.kind == SymbolKind::File {
            symbol_value(ui, p, image, project, s, &mut st.value, act);
        }
    }
    if writable {
        symbol_actions(ui, st, chosen, &users, act);
    }
}

fn symbol_filter<'a>(ui: &mut egui::Ui, st: &mut SymbolsState, p: &'a Pack, writable: bool, act: &mut Option<SymAct>) -> Vec<&'a Symbol> {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(
                "Named addresses: RAM variables, and single values in the file. A map can name the symbols that feed it in its Properties.",
            )
            .weak(),
        );
        if writable && ui.button("New symbol").clicked() {
            *act = Some(SymAct::New);
        }
    });
    ui.horizontal(|ui| {
        let l = ui.label("Find");
        ui.add(egui::TextEdit::singleline(&mut st.filter).hint_text("name, ID or address").desired_width(220.0)).labelled_by(l.id);
        let shown = p.find_symbols(&st.filter);
        ui.label(RichText::new(format!("{} of {}", shown.len(), p.symbols.len())).weak());
        shown
    })
    .inner
}

fn symbol_rows(ui: &mut egui::Ui, st: &mut SymbolsState, p: &Pack, image: &Image, element: &str, shown: &[&Symbol]) {
    // The list: one row per symbol, only the rows in view are drawn.
    let widths = [190.0, 50.0, 90.0, 70.0, 60.0, 110.0];
    ui.horizontal(|ui| {
        for (w, t) in widths.iter().zip(["Name", "Where", "Address", "Type", "Unit", "Value now"]) {
            cell(ui, *w, egui::Label::new(RichText::new(t).strong()));
        }
    });
    let height = (ui.available_height() * 0.4).clamp(90.0, 240.0);
    egui::ScrollArea::vertical().id_salt("mm-symbols").max_height(height).auto_shrink([false, true]).show_rows(
        ui,
        ROW,
        shown.len(),
        |ui, range| {
            for s in &shown[range] {
                ui.horizontal(|ui| {
                    let chosen = !st.creating && st.picked.as_deref() == Some(s.id.as_str());
                    if cell(ui, widths[0], egui::Button::selectable(chosen, s.name.as_str()).frame_when_inactive(false)).clicked() {
                        st.picked = Some(s.id.clone());
                        st.creating = false;
                        st.form_for = None;
                        st.dirty = false;
                    }
                    cell(ui, widths[1], egui::Label::new(s.kind.label()));
                    cell(ui, widths[2], egui::Label::new(RichText::new(s.address_text()).monospace()));
                    cell(ui, widths[3], egui::Label::new(s.storage.label()));
                    cell(ui, widths[4], egui::Label::new(s.unit.as_str()));
                    let value = if s.kind == SymbolKind::File && s.element_id != element {
                        "Other element".to_string()
                    } else {
                        p.symbol_value(s, image).map_or_else(String::new, |v| v.text)
                    };
                    cell(ui, widths[5], egui::Label::new(value));
                });
            }
        },
    );
    if p.symbols.is_empty() && !st.creating {
        ui.label(RichText::new("This pack has no symbols.").weak());
    }
    ui.separator();
}

fn sync_symbol_form(st: &mut SymbolsState, pack_id: &str, chosen: Option<&Symbol>, generation: u64) {
    if st.creating {
        if st.form_for.is_none() {
            st.form_for = Some((pack_id.to_owned(), None, generation));
        }
    } else if let Some(s) = chosen {
        let key = (pack_id.to_owned(), Some(s.id.clone()), generation);
        if st.form_for.as_ref() != Some(&key) {
            let same = st.form_for.as_ref().is_some_and(|(a, b, _)| *a == key.0 && *b == key.1);
            if !(st.dirty && same) {
                st.form = SymbolForm::of(s);
                st.dirty = false;
                st.value.clear();
            }
            st.form_for = Some(key);
        }
    }
}

fn symbol_fields(ui: &mut egui::Ui, f: &mut SymbolForm, p: &Pack, formula: Option<&str>) -> bool {
    let mut changed = false;
    egui::Grid::new("mm-symbol-form").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        let l = ui.label("Name");
        changed |= ui.add(egui::TextEdit::singleline(&mut f.name).desired_width(280.0)).labelled_by(l.id).changed();
        ui.end_row();
        let l = ui.label("Description");
        changed |= ui.add(egui::TextEdit::singleline(&mut f.description).desired_width(280.0)).labelled_by(l.id).changed();
        ui.end_row();
        ui.label("Where");
        ui.horizontal(|ui| {
            changed |= ui
                .selectable_value(&mut f.kind, SymbolKind::Ram, "RAM")
                .on_hover_text("An address in the processor's RAM. The editor has no live connection: this is information.")
                .changed();
            changed |= ui
                .selectable_value(&mut f.kind, SymbolKind::File, "In the file")
                .on_hover_text("One value at an offset in the file")
                .changed();
        });
        ui.end_row();
        let l = ui.label(if f.kind == SymbolKind::Ram { "Processor address" } else { "File offset" });
        changed |= ui
            .add(egui::TextEdit::singleline(&mut f.address).hint_text("hex").font(egui::TextStyle::Monospace).desired_width(120.0))
            .labelled_by(l.id)
            .changed();
        ui.end_row();
        let l = ui.label("Data");
        ui.horizontal(|ui| {
            changed |=
                storage_picker(ui, egui::ComboBox::from_id_salt("mm-symbol-storage").width(110.0), &mut f.storage, Some(&mut f.signed))
                    .labelled_by(l.id)
                    .changed();
        });
        ui.end_row();
        if let Some(formula) = formula {
            ui.label("Conversion");
            ui.label(RichText::new(format!("formula: {formula} (kept as it is)")).weak());
            ui.end_row();
        } else {
            let l = ui.label("Factor, offset");
            ui.horizontal(|ui| {
                changed |= ui.add(egui::TextEdit::singleline(&mut f.factor).desired_width(80.0)).labelled_by(l.id).changed();
                let r = ui.add(egui::TextEdit::singleline(&mut f.offset).desired_width(80.0));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Offset"));
                changed |= r.changed();
            });
            ui.end_row();
        }
        let l = ui.label("Unit, digits");
        ui.horizontal(|ui| {
            changed |= ui.add(egui::TextEdit::singleline(&mut f.unit).desired_width(80.0)).labelled_by(l.id).changed();
            let r = ui.add(egui::TextEdit::singleline(&mut f.precision).hint_text("auto").desired_width(40.0));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Digits after the point"));
            changed |= r.changed();
        });
        ui.end_row();
        let l = ui.label("Texts from");
        changed |= value_table_picker(
            ui,
            egui::ComboBox::from_id_salt("mm-symbol-table"),
            &mut f.value_table,
            p.value_tables.iter().map(|t| (t.id.as_str(), t.name.as_str())),
            "none",
        )
        .labelled_by(l.id)
        .changed();
        ui.end_row();
    });
    changed
}

fn symbol_details(ui: &mut egui::Ui, p: &Pack, s: &Symbol, users: &[&str]) {
    if let Some(note) = p.ram_note(s) {
        ui.label(RichText::new(format!("RAM {}: {note}", s.address_text())).weak().color(if note.starts_with("outside") {
            crate::theme::pal().warning()
        } else {
            ui.visuals().weak_text_color()
        }));
    }
    if !users.is_empty() {
        ui.label(RichText::new(format!("Used as an input by: {}", users.join(", "))).weak());
    }
}

fn symbol_value(ui: &mut egui::Ui, p: &Pack, image: &Image, project: &Project, s: &Symbol, value: &mut String, act: &mut Option<SymAct>) {
    if s.element_id != project.active_element().element_id {
        ui.weak("This symbol belongs to another element. Its value is unavailable in this view.");
        return;
    }
    let writable = project.is_writable();
    ui.horizontal(|ui| {
        let now = p.symbol_value(s, image);
        match &now {
            Some(v) => ui.label(format!("Now: {}{}{}", v.text, if s.unit.is_empty() { "" } else { " " }, s.unit)),
            None => ui.colored_label(crate::theme::pal().warning(), "Not in this file"),
        };
        if ui.button("Go to").on_hover_text("Show it in the hex view").clicked() {
            *act = Some(SymAct::GoTo(s.id.clone()));
        }
        if p.is_source() {
            return;
        }
        let l = ui.label("Set to");
        let r = ui.add_enabled(writable, egui::TextEdit::singleline(value).desired_width(90.0)).labelled_by(l.id);
        let go = ui
            .add_enabled(writable && !value.trim().is_empty(), egui::Button::new("Set"))
            .on_hover_text("Write the value (an edit like any other: Ctrl+Z undoes it)");
        if go.clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !value.trim().is_empty()) {
            *act = Some(SymAct::SetValue(s.id.clone()));
        }
        if !writable {
            ui.label(RichText::new("read-only").weak());
        }
    });
}

fn symbol_actions(ui: &mut egui::Ui, st: &mut SymbolsState, chosen: Option<&Symbol>, users: &[&str], act: &mut Option<SymAct>) {
    ui.horizontal_wrapped(|ui| {
        let can = st.dirty || st.creating;
        if dialog::primary(ui, if st.creating { "Add" } else { "Apply" }, can && !st.form.name.trim().is_empty())
            .on_hover_text("Check and save (one undo step)")
            .clicked()
        {
            *act = Some(SymAct::Save);
        }
        if dialog::secondary(ui, "Revert", can).clicked() {
            st.form_for = None;
            st.dirty = false;
            st.creating = false;
        }
        if let Some(s) = chosen {
            let remove = dialog::danger(ui, "Remove symbol", users.is_empty());
            if !users.is_empty() {
                remove.on_disabled_hover_text(format!(
                    "{} map(s) name it as an input: {}. Clear it in their Properties first.",
                    users.len(),
                    users.join(", ")
                ));
            } else if remove.clicked() {
                *act = Some(SymAct::Remove(s.id.clone()));
            }
        }
    });
}

// ----- fault tables ---------------------------------------------------------

#[derive(Clone)]
struct ColumnForm {
    name: String,
    role: FaultRole,
    address: String,
    storage: DataMode,
    signed: bool,
    stride: String,
    per_fault: String,
    code_format: Option<CodeFormat>,
    value_table: Option<String>,
    /// Kept from the column as it was (the form has no field for it).
    bits: Option<le_core::maps::BitField>,
}

impl ColumnForm {
    fn of(c: &FaultColumn) -> ColumnForm {
        ColumnForm {
            name: c.name.clone(),
            role: c.role,
            address: format!("{:X}", c.address),
            storage: c.storage,
            signed: c.signed,
            stride: c.stride.map(|s| s.to_string()).unwrap_or_default(),
            per_fault: c.per_fault.to_string(),
            code_format: c.code_format,
            value_table: c.value_table.clone(),
            bits: c.bits,
        }
    }

    fn column(&self) -> Result<FaultColumn, String> {
        let name = self.name.trim().to_string();
        Ok(FaultColumn {
            address: parse_hex(&self.address).map_err(|e| format!("column \"{name}\": {e}"))?,
            stride: match self.stride.trim() {
                "" => None,
                s => Some(s.parse::<u64>().map_err(|_| format!("column \"{name}\": the stride is a number of bytes"))?),
            },
            per_fault: self.per_fault.trim().parse::<u32>().map_err(|_| format!("column \"{name}\": entries per fault is a number"))?,
            name,
            role: self.role,
            storage: self.storage,
            signed: self.signed && !self.storage.is_float(),
            bits: self.bits,
            code_format: self.code_format.filter(|_| self.role.is_code()),
            value_table: self.value_table.clone(),
        })
    }
}

struct Preview {
    table: String,
    rows: Vec<u32>,
    outcome: Result<Vec<CellChange>, String>,
}

#[derive(Default)]
pub struct FaultsState {
    picked: Option<String>,
    find: String,
    hits: Vec<Hit>,
    hits_key: Option<(String, String, u64, u64)>,
    hit_at: usize,
    row: Option<u32>,
    scroll_to: Option<u32>,
    /// The cell being typed into: fault, grid column, text.
    editing: Option<(u32, usize, String)>,
    preview: Option<Preview>,
    // The definition as typed.
    form_name: String,
    form_count: String,
    form_columns: Vec<ColumnForm>,
    form_for: Option<(String, String, u64)>,
    dirty: bool,
}

pub(super) enum FaultAct {
    New,
    Save,
    Remove(String),
    SetCell {
        row: u32,
        column: usize,
        entry: u32,
        text: String,
    },
    /// Work out and show what switching these faults off would change.
    Preview(Vec<u32>),
    Apply,
}

fn grid_width(title: &str) -> f32 {
    (title.chars().count() as f32 * 7.5 + 16.0).max(84.0)
}

fn role_note(c: &FaultColumn) -> String {
    format!(
        "{}, at {:X}, {}{}",
        c.role.label(),
        c.address,
        c.storage.label(),
        if c.per_fault > 1 { format!(", {} a fault", c.per_fault) } else { String::new() }
    )
}

/// The Faults tab of the map manager: the pack's fault tables, a code finder,
/// the picked table's cells, a switch-off preview and the table's definition.
pub(super) fn faults_tab(
    ui: &mut egui::Ui,
    st: &mut FaultsState,
    p: &Pack,
    image: &Image,
    project: &Project,
    generation: u64,
    act: &mut Option<FaultAct>,
) {
    let writable = project.is_writable() && !p.is_source();
    if !writable {
        st.editing = None;
        st.preview = None;
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new("Tables of fault codes and the settings beside them, one row a fault.").weak());
        if writable && ui.button("New fault table").clicked() {
            *act = Some(FaultAct::New);
        }
    });
    if p.fault_tables.is_empty() {
        ui.label(RichText::new("This pack has no fault tables.").weak());
        return;
    }
    if st.picked.as_ref().is_none_or(|id| !p.fault_tables.iter().any(|t| &t.id == id)) {
        st.picked = p.fault_tables.first().map(|t| t.id.clone());
    }
    ui.horizontal_wrapped(|ui| {
        for t in &p.fault_tables {
            if ui.selectable_label(st.picked.as_deref() == Some(t.id.as_str()), format!("{} ({})", t.name, t.count)).clicked() {
                st.picked = Some(t.id.clone());
                st.row = None;
                st.editing = None;
                st.preview = None;
            }
        }
    });
    ui.separator();
    let Some(table) = st.picked.as_ref().and_then(|id| p.fault_tables.iter().find(|t| &t.id == id)) else { return };
    if table.element_id != project.active_element().element_id {
        st.editing = None;
        st.preview = None;
        ui.weak("This fault table belongs to another element. Its cells are unavailable in this view.");
        return;
    }
    sync_faults(st, p, image, table, generation);
    fault_find_bar(ui, st, writable, p.is_source(), act);
    fault_grid(ui, st, p, image, table, writable, act);
    if writable {
        fault_preview(ui, st, table, writable, act);
        fault_definition(ui, st, p, table, act);
    } else {
        ui.collapsing("Definition of this table", |ui| {
            for column in &table.columns {
                ui.label(format!("{} · {}", column.name, role_note(column)));
            }
        });
    }
}

/// Keep the definition form and the found codes in step with the table.
fn sync_faults(st: &mut FaultsState, p: &Pack, image: &Image, table: &le_core::faults::FaultTable, generation: u64) {
    // The definition form follows the table, unless it has been typed into.
    let key = (p.pack_id.clone(), table.id.clone(), generation);
    if st.form_for.as_ref() != Some(&key) {
        let same = st.form_for.as_ref().is_some_and(|(a, b, _)| *a == key.0 && *b == key.1);
        if !(st.dirty && same) {
            st.form_name = table.name.clone();
            st.form_count = table.count.to_string();
            st.form_columns = table.columns.iter().map(ColumnForm::of).collect();
            st.dirty = false;
        }
        st.form_for = Some(key);
    }
    // Find: the cells of the code columns that hold the typed code.
    let hits_key = (table.id.clone(), st.find.clone(), image.revision(), generation);
    if st.hits_key.as_ref() != Some(&hits_key) {
        st.hits = table.find_code(p, image, &st.find);
        st.hits_key = Some(hits_key);
        st.hit_at = st.hit_at.min(st.hits.len().saturating_sub(1));
    }
}

/// Find a code, step through the hits and switch off faults.
fn fault_find_bar(ui: &mut egui::Ui, st: &mut FaultsState, writable: bool, source: bool, act: &mut Option<FaultAct>) {
    ui.horizontal(|ui| {
        let l = ui.label("Find a code");
        let r = ui.add(egui::TextEdit::singleline(&mut st.find).hint_text("P0401, 0401 or 0x0401").desired_width(170.0)).labelled_by(l.id);
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let n = st.hits.len();
        if st.find.trim().is_empty() {
            ui.label(RichText::new("").weak());
        } else if n == 0 {
            ui.label(RichText::new("no match").weak());
        } else {
            ui.label(RichText::new(format!("{} of {n}", st.hit_at + 1)).weak());
        }
        let go = |st: &mut FaultsState, delta: isize| {
            if st.hits.is_empty() {
                return;
            }
            let n = st.hits.len() as isize;
            st.hit_at = ((st.hit_at as isize + delta).rem_euclid(n)) as usize;
            let row = st.hits[st.hit_at].row;
            st.row = Some(row);
            st.scroll_to = Some(row);
        };
        if ui.add_enabled(n > 0, egui::Button::new("Previous")).clicked() {
            go(st, -1);
        }
        if ui.add_enabled(n > 0, egui::Button::new("Next")).clicked() || (enter && n > 0) {
            go(st, 1);
        }
        if source {
            return;
        }
        let can = writable;
        let row_text = st.row.map(|r| format!("Switch off fault {}…", r + 1));
        if ui
            .add_enabled(can && st.row.is_some(), egui::Button::new(row_text.unwrap_or_else(|| "Switch off…".into())))
            .on_hover_text("Set the enable and class cells of the chosen fault to 0 (shows what changes first)")
            .clicked()
        {
            *act = st.row.map(|r| FaultAct::Preview(vec![r]));
        }
        let rows: Vec<u32> = {
            let mut r: Vec<u32> = st.hits.iter().map(|h| h.row).collect();
            r.dedup();
            r
        };
        if ui.add_enabled(can && !rows.is_empty(), egui::Button::new(format!("Switch off the {} found…", rows.len()))).clicked() {
            *act = Some(FaultAct::Preview(rows));
        }
        if !writable {
            ui.label(RichText::new("read-only").weak());
        }
    });
}

/// The table's cells, one row a fault; double-click edits a cell.
fn fault_grid(
    ui: &mut egui::Ui,
    st: &mut FaultsState,
    p: &Pack,
    image: &Image,
    table: &le_core::faults::FaultTable,
    writable: bool,
    act: &mut Option<FaultAct>,
) {
    // The grid.
    let grid = table.grid_columns();
    let widths: Vec<f32> =
        grid.iter().map(|g| grid_width(&g.title).max(if table.columns[g.column].is_obd() { 70.0 } else { 0.0 })).collect();
    let number_w = 56.0;
    let height = (ui.available_height() - 150.0).clamp(120.0, 420.0);
    egui::ScrollArea::horizontal().id_salt("mm-fault-h").auto_shrink([false, true]).show(ui, |ui| {
        ui.horizontal(|ui| {
            cell(ui, number_w, egui::Label::new(RichText::new("Fault").strong()));
            for (g, w) in grid.iter().zip(&widths) {
                let c = &table.columns[g.column];
                cell(ui, *w, egui::Label::new(RichText::new(&g.title).strong())).on_hover_text(role_note(c));
            }
        });
        let mut area = egui::ScrollArea::vertical().id_salt("mm-fault-v").max_height(height).auto_shrink([false, true]);
        if let Some(row) = st.scroll_to.take() {
            area = area.vertical_scroll_offset((row as f32 * ROW - ROW * 3.0).max(0.0));
        }
        area.show_rows(ui, ROW, table.count as usize, |ui, range| {
            for row in range {
                let row = row as u32;
                ui.horizontal(|ui| {
                    let picked = st.row == Some(row);
                    if cell(ui, number_w, egui::Button::selectable(picked, (row + 1).to_string()).frame_when_inactive(false)).clicked() {
                        st.row = Some(row);
                    }
                    for (g, w) in grid.iter().zip(&widths) {
                        let c = table.cell(p, image, g.column, row, g.entry);
                        let is_hit = st.hits.iter().any(|h| h.row == row && h.column == g.column && h.entry == g.entry);
                        if st.editing.as_ref().is_some_and(|(r, col, _)| *r == row && *col == grid_index(&grid, g.column, g.entry)) {
                            let Some((_, _, text)) = &mut st.editing else { continue };
                            let r = cell(ui, *w, egui::TextEdit::singleline(text).desired_width(*w - 6.0));
                            let what = format!("{} of fault {}", g.title, row + 1);
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &what));
                            if !r.has_focus() && !r.lost_focus() {
                                r.request_focus();
                            }
                            let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                            if escape {
                                st.editing = None;
                            } else if enter || r.lost_focus() {
                                let typed = text.clone();
                                st.editing = None;
                                *act = Some(FaultAct::SetCell { row, column: g.column, entry: g.entry, text: typed });
                            }
                            continue;
                        }
                        let Some(c) = c else {
                            cell(ui, *w, egui::Label::new(RichText::new("—").weak()));
                            continue;
                        };
                        let mut text = RichText::new(c.text.as_str()).monospace();
                        if is_hit {
                            text = text.background_color(ui.visuals().selection.bg_fill).color(ui.visuals().selection.stroke.color);
                        } else if c.changed {
                            text = text.strong().color(crate::theme::pal().warning());
                        }
                        let r = cell(ui, *w, egui::Label::new(text).sense(egui::Sense::click()));
                        if r.clicked() {
                            st.row = Some(row);
                        }
                        if r.double_clicked() && writable {
                            st.row = Some(row);
                            st.editing = Some((row, grid_index(&grid, g.column, g.entry), c.text.clone()));
                        }
                    }
                });
            }
        });
    });
    if p.is_source() {
        return;
    }
    if !writable {
        ui.label(RichText::new("This project is read-only: cells cannot be changed.").weak());
    } else {
        ui.label(
            RichText::new(
                "Double-click a cell to change it (a code as P0401 or hex, a number, or a name from its value table). Ctrl+Z undoes.",
            )
            .weak()
            .small(),
        );
    }
}

/// What "switch off" would change, before it does.
fn fault_preview(ui: &mut egui::Ui, st: &mut FaultsState, table: &le_core::faults::FaultTable, writable: bool, act: &mut Option<FaultAct>) {
    let mut close_preview = false;
    if let Some(pv) = st.preview.as_ref().filter(|pv| pv.table == table.id) {
        ui.separator();
        match &pv.outcome {
            Err(e) => {
                ui.colored_label(crate::theme::pal().warning(), e);
                close_preview |= ui.button("Close").clicked();
            }
            Ok(changes) => {
                let faults = pv.rows.len();
                ui.strong(format!(
                    "Switch off {faults} fault{}: {} cell{} change",
                    if faults == 1 { "" } else { "s" },
                    changes.len(),
                    if changes.len() == 1 { "" } else { "s" }
                ));
                ui.label(RichText::new("This sets the enable and class cells of these faults in the table to 0. It changes these table cells and nothing else: what a particular ECU does with them is not known here, and codes and masks are left as they are.").weak());
                egui::ScrollArea::vertical().id_salt("mm-fault-preview").max_height(120.0).show_rows(
                    ui,
                    ROW,
                    changes.len(),
                    |ui, range| {
                        for c in &changes[range] {
                            let entry = if table.columns[c.column].per_fault > 1 { format!(" {}", c.entry + 1) } else { String::new() };
                            ui.label(
                                RichText::new(format!("fault {}  {}{entry}:  {}  →  {}", c.row + 1, c.column_name, c.old, c.new))
                                    .monospace(),
                            );
                        }
                    },
                );
                ui.horizontal_wrapped(|ui| {
                    if dialog::primary(ui, "Apply", writable && !changes.is_empty()).clicked() {
                        *act = Some(FaultAct::Apply);
                    }
                    close_preview |= dialog::secondary(ui, "Cancel", true).clicked();
                    if changes.is_empty() {
                        ui.label(RichText::new("Nothing to change: those cells are already 0.").weak());
                    }
                });
            }
        }
    }
    if close_preview {
        st.preview = None;
    }
}

/// The table's definition: name, size and columns, applied as one undo step.
fn fault_definition(ui: &mut egui::Ui, st: &mut FaultsState, p: &Pack, table: &le_core::faults::FaultTable, act: &mut Option<FaultAct>) {
    ui.add_space(4.0);
    egui::CollapsingHeader::new("Definition of this table").id_salt("mm-fault-def").show(ui, |ui| {
        let mut changed = false;
        egui::Grid::new("mm-fault-fields").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
            let l = ui.label("Name");
            changed |= ui.add(egui::TextEdit::singleline(&mut st.form_name).desired_width(260.0)).labelled_by(l.id).changed();
            ui.end_row();
            let l = ui.label("Number of faults");
            changed |= ui.add(egui::TextEdit::singleline(&mut st.form_count).desired_width(80.0)).labelled_by(l.id).changed();
            ui.end_row();
        });
        let mut remove = None;
        egui::Grid::new("mm-fault-columns").striped(true).spacing([6.0, 4.0]).show(ui, |ui| {
            for t in ["Column", "Role", "Address", "Data", "Stride", "A fault", "Code as", "Texts from", ""] {
                ui.label(RichText::new(t).strong().small());
            }
            ui.end_row();
            for (i, c) in st.form_columns.iter_mut().enumerate() {
                changed |= named_edit(ui, &mut c.name, 110.0, "Column name");
                egui::ComboBox::from_id_salt(("mm-fault-role", i))
                    .selected_text(c.role.label())
                    .width(100.0)
                    .show_ui(ui, |ui| {
                        for r in FaultRole::ALL {
                            changed |= ui.selectable_value(&mut c.role, r, r.label()).changed();
                        }
                    })
                    .response
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Role"));
                changed |= named_edit(ui, &mut c.address, 80.0, "Column address");
                let data = storage_picker(ui, egui::ComboBox::from_id_salt(("mm-fault-data", i)).width(90.0), &mut c.storage, None);
                data.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Data type"));
                changed |= data.changed();
                changed |= named_edit(ui, &mut c.stride, 48.0, "Stride in bytes");
                changed |= named_edit(ui, &mut c.per_fault, 30.0, "Entries per fault");
                ui.add_enabled_ui(c.role.is_code(), |ui| {
                    let text = match c.code_format {
                        Some(CodeFormat::Obd) => "OBD",
                        Some(CodeFormat::Raw) => "hex",
                        None => "hex",
                    };
                    egui::ComboBox::from_id_salt(("mm-fault-fmt", i))
                        .selected_text(text)
                        .width(60.0)
                        .show_ui(ui, |ui| {
                            changed |= ui.selectable_value(&mut c.code_format, Some(CodeFormat::Obd), "OBD (P0123)").changed();
                            changed |= ui.selectable_value(&mut c.code_format, Some(CodeFormat::Raw), "hex").changed();
                        })
                        .response
                        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Show codes as"));
                });
                let texts = value_table_picker(
                    ui,
                    egui::ComboBox::from_id_salt(("mm-fault-vt", i)).width(90.0),
                    &mut c.value_table,
                    p.value_tables.iter().map(|t| (t.id.as_str(), t.name.as_str())),
                    "none",
                );
                texts.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Texts from"));
                changed |= texts.changed();
                if ui.small_button("Remove").on_hover_text("Take this column out of the table").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
        if let Some(i) = remove
            && st.form_columns.len() > 1
        {
            st.form_columns.remove(i);
            changed = true;
        }
        if ui.button("Add column").clicked() {
            let last = st.form_columns.last().cloned();
            st.form_columns.push(ColumnForm {
                name: "New column".into(),
                role: FaultRole::Other,
                address: last.map(|c| c.address).unwrap_or_else(|| "0".into()),
                storage: DataMode::U8,
                signed: false,
                stride: String::new(),
                per_fault: "1".into(),
                code_format: None,
                value_table: None,
                bits: None,
            });
            changed = true;
        }
        if changed {
            st.dirty = true;
        }
        ui.horizontal(|ui| {
            if dialog::primary(ui, "Apply", st.dirty).on_hover_text("Check and save the table (one undo step)").clicked() {
                *act = Some(FaultAct::Save);
            }
            if dialog::secondary(ui, "Revert", st.dirty).clicked() {
                st.form_for = None;
                st.dirty = false;
            }
            if ui.button("Remove table").on_hover_text("Take the table out of the pack (the bytes stay)").clicked() {
                *act = Some(FaultAct::Remove(table.id.clone()));
            }
        });
    });
}

/// A one-line text box with a name a screen reader can say.
fn named_edit(ui: &mut egui::Ui, text: &mut String, width: f32, name: &str) -> bool {
    let r = ui.add(egui::TextEdit::singleline(text).desired_width(width));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
    r.changed()
}

/// The position of (column, entry) among the grid's columns.
fn grid_index(grid: &[le_core::faults::GridColumn], column: usize, entry: u32) -> usize {
    grid.iter().position(|g| g.column == column && g.entry == entry).unwrap_or(0)
}

// ----- what the tabs ask for ------------------------------------------------

impl MapsUi {
    pub(super) fn symbols_act(&mut self, act: SymAct, project: &mut Project, grid: &mut HexGrid) {
        let pack_id = self.manager.pack.clone().unwrap_or_default();
        let Some(mut p) = project.pack(&pack_id).cloned() else { return };
        let note = |ok: bool, text: String| Some((text, !ok));
        if !matches!(&act, SymAct::GoTo(_)) && (p.is_source() || !project.is_writable()) {
            return;
        }
        let first_element = project.active_element().element_id.clone();
        match act {
            SymAct::New => {
                let st = &mut self.manager.syms;
                st.creating = true;
                st.picked = None;
                st.form = SymbolForm::default();
                st.form_for = None;
                st.dirty = false;
            }
            SymAct::Save => {
                let st = &self.manager.syms;
                let result = (|| -> Result<(Pack, String, String, bool), String> {
                    let creating = st.creating;
                    let id = if creating {
                        (1..).map(|n| format!("symbol-{n}")).find(|id| p.symbol(id).is_none()).unwrap_or_default()
                    } else {
                        st.picked.clone().ok_or("no symbol is chosen")?
                    };
                    let base = if creating {
                        Symbol::ram(&id, "", 0, st.form.storage)
                    } else {
                        p.symbol(&id).cloned().ok_or("the symbol is gone")?
                    };
                    let sym = st.form.apply(&base, &first_element)?;
                    let name = sym.name.clone();
                    match p.symbols.iter_mut().find(|s| s.id == id) {
                        Some(slot) => *slot = sym,
                        None => p.symbols.push(sym),
                    }
                    p.validate()?;
                    let elements = project.manifest().elements.clone();
                    p.validate_placement(|e| elements.iter().find(|x| x.element_id == e).map(|x| x.length as usize))?;
                    Ok((p.clone(), id, name, creating))
                })();
                match result {
                    Ok((after, id, name, creating)) => {
                        let label = format!("{} symbol {name}", if creating { "add" } else { "edit" });
                        let ok = self.change_packs(project, &label, vec![(pack_id, Some(after))]);
                        if ok {
                            let st = &mut self.manager.syms;
                            (st.picked, st.creating, st.dirty, st.form_for) = (Some(id), false, false, None);
                        }
                        self.manager.note = note(ok, format!("symbol {name} saved"));
                    }
                    Err(e) => self.manager.note = note(false, e),
                }
            }
            SymAct::Remove(id) => {
                if p.symbol_in_use(&id) {
                    self.manager.note = note(false, "a map names this symbol as an input; clear it in the map's Properties first".into());
                    return;
                }
                let name = p.symbol(&id).map(|s| s.name.clone()).unwrap_or_default();
                p.symbols.retain(|s| s.id != id);
                let ok = self.change_packs(project, &format!("remove symbol {name}"), vec![(pack_id, Some(p))]);
                if ok {
                    let st = &mut self.manager.syms;
                    (st.picked, st.form_for, st.dirty) = (None, None, false);
                }
                self.manager.note = note(ok, format!("symbol {name} removed"));
            }
            SymAct::GoTo(id) => {
                let Some(s) = p.symbol(&id) else { return };
                match (s.extent(), Some(project.active_element())) {
                    (Some(r), Some(e)) if s.element_id == e.element_id && r.end <= grid.image.len() => {
                        grid.select_ranges(vec![r.clone()]);
                        grid.jump(r.start);
                        self.manager.note = note(true, format!("{} is at {:X}", s.name, r.start));
                    }
                    _ => self.manager.note = note(false, format!("{} is not in the file shown in the hex view", s.name)),
                }
            }
            SymAct::SetValue(id) => {
                if p.symbol(&id).is_none_or(|s| s.element_id != first_element) {
                    self.manager.note = note(false, "The symbol is outside the displayed element.".into());
                    return;
                }
                let text = self.manager.syms.value.clone();
                // The text shown is rounded: typed back it must not store a neighbour.
                let shown = p.symbol(&id).and_then(|s| p.symbol_value(s, &grid.image));
                if shown.is_some_and(|v| v.text.trim() == text.trim()) {
                    self.manager.note = note(true, "it already has that value".into());
                    return;
                }
                match p.propose_symbol_value(&id, &grid.image, &text) {
                    Ok(proposal) if proposal.is_empty() => self.manager.note = note(true, "it already has that value".into()),
                    Ok(proposal) => {
                        grid.changes.seal();
                        grid.commit(proposal);
                        self.manager.syms.value.clear();
                        self.manager.note = note(true, "value set".into());
                    }
                    Err(e) => self.manager.note = note(false, e),
                }
            }
        }
    }

    pub(super) fn faults_act(&mut self, act: FaultAct, project: &mut Project, grid: &mut HexGrid) {
        let pack_id = self.manager.pack.clone().unwrap_or_default();
        let Some(mut p) = project.pack(&pack_id).cloned() else { return };
        let note = |ok: bool, text: String| Some((text, !ok));
        if p.is_source() || !project.is_writable() {
            self.manager.faults.editing = None;
            self.manager.faults.preview = None;
            return;
        }
        let first_element = project.active_element().element_id.clone();
        let picked = self.manager.faults.picked.clone();
        // Recheck a queued edit against the current definition. In particular
        // Apply targets the preview's table, even if the selection has moved.
        let target = match &act {
            FaultAct::SetCell { .. } | FaultAct::Preview(_) => picked.as_ref(),
            FaultAct::Apply => self.manager.faults.preview.as_ref().map(|pv| &pv.table),
            _ => None,
        };
        if target.is_some_and(|id| !p.fault_tables.iter().any(|t| &t.id == id && t.element_id == first_element)) {
            self.manager.faults.preview = None;
            self.manager.note = note(false, "The fault table is outside the displayed element.".into());
            return;
        }
        match act {
            FaultAct::New => {
                let id = (1..).map(|n| format!("faults-{n}")).find(|id| p.fault_tables.iter().all(|t| &t.id != id)).unwrap_or_default();
                p.fault_tables.push(FaultTable::new(
                    &id,
                    "New fault table",
                    &first_element,
                    1,
                    vec![FaultColumn {
                        code_format: Some(CodeFormat::Obd),
                        ..FaultColumn::new("Code", FaultRole::Code, 0, DataMode::U16HiLo)
                    }],
                ));
                let ok = self.change_packs(project, "add fault table", vec![(pack_id, Some(p))]);
                if ok {
                    self.manager.faults.picked = Some(id);
                    self.manager.faults.form_for = None;
                }
                self.manager.note = note(ok, "fault table added; set its columns in its definition".into());
            }
            FaultAct::Save => {
                let Some(id) = picked else { return };
                let st = &self.manager.faults;
                let result = (|| -> Result<(Pack, String), String> {
                    let old = p.fault_tables.iter().find(|t| t.id == id).cloned().ok_or("the table is gone")?;
                    let count = st.form_count.trim().parse::<u32>().map_err(|_| "the number of faults is a number".to_string())?;
                    let columns = st.form_columns.iter().map(ColumnForm::column).collect::<Result<Vec<_>, _>>()?;
                    let table = FaultTable { name: st.form_name.trim().to_string(), count, columns, ..old };
                    let name = table.name.clone();
                    if let Some(slot) = p.fault_tables.iter_mut().find(|t| t.id == id) {
                        *slot = table;
                    }
                    p.validate()?;
                    let elements = project.manifest().elements.clone();
                    p.validate_placement(|e| elements.iter().find(|x| x.element_id == e).map(|x| x.length as usize))?;
                    Ok((p.clone(), name))
                })();
                match result {
                    Ok((after, name)) => {
                        let ok = self.change_packs(project, &format!("edit fault table {name}"), vec![(pack_id, Some(after))]);
                        if ok {
                            self.manager.faults.dirty = false;
                            self.manager.faults.form_for = None;
                            self.manager.faults.preview = None;
                        }
                        self.manager.note = note(ok, format!("fault table {name} saved"));
                    }
                    Err(e) => self.manager.note = note(false, e),
                }
            }
            FaultAct::Remove(id) => {
                p.fault_tables.retain(|t| t.id != id);
                let ok = self.change_packs(project, "remove fault table", vec![(pack_id, Some(p))]);
                if ok {
                    let st = &mut self.manager.faults;
                    (st.picked, st.form_for, st.dirty, st.preview, st.row) = (None, None, false, None, None);
                }
                self.manager.note = note(ok, "fault table removed".into());
            }
            FaultAct::SetCell { row, column, entry, text } => {
                let Some(table) = picked.and_then(|id| p.fault_tables.iter().find(|t| t.id == id)) else { return };
                match table.propose_cell(&p, &grid.image, column, row, entry, &text) {
                    Ok(proposal) if proposal.is_empty() => {}
                    Ok(proposal) => {
                        grid.changes.seal();
                        grid.commit(proposal);
                        self.manager.note = note(true, format!("fault {} changed", row + 1));
                    }
                    Err(e) => self.manager.note = note(false, e),
                }
            }
            FaultAct::Preview(rows) => {
                let Some(table) = picked.and_then(|id| p.fault_tables.iter().find(|t| t.id == id)) else { return };
                let outcome = table.switch_off(&p, &grid.image, &rows).map(|s| s.changes);
                self.manager.faults.preview = Some(Preview { table: table.id.clone(), rows, outcome });
            }
            FaultAct::Apply => {
                let Some(pv) = self.manager.faults.preview.take() else { return };
                let Some(table) = p.fault_tables.iter().find(|t| t.id == pv.table) else { return };
                // Worked out again on the bytes as they are now.
                match table.switch_off(&p, &grid.image, &pv.rows) {
                    Ok(s) if s.proposal.is_empty() => self.manager.note = note(true, "nothing to change".into()),
                    Ok(s) => {
                        let n = s.changes.len();
                        grid.changes.seal();
                        grid.commit(s.proposal);
                        self.manager.note = note(true, format!("{n} cell{} set to 0", if n == 1 { "" } else { "s" }));
                    }
                    Err(e) => self.manager.note = note(false, e),
                }
            }
        }
    }
}

#[cfg(test)]
impl SymbolsState {
    /// Type into the form of the symbol being made or edited.
    pub(super) fn fill(&mut self, name: &str, kind: SymbolKind, address: &str, storage: DataMode) {
        self.form.name = name.into();
        self.form.kind = kind;
        self.form.address = address.into();
        self.form.storage = storage;
        self.dirty = true;
    }

    pub(super) fn type_value(&mut self, text: &str) {
        self.value = text.into();
    }

    pub(super) fn pick(&mut self, id: &str) {
        self.picked = Some(id.into());
        self.creating = false;
        self.form_for = None;
    }
}

#[cfg(test)]
impl FaultsState {
    pub(super) fn find_text(&mut self, text: &str) {
        self.find = text.into();
    }

    pub(super) fn pick_row(&mut self, row: u32) {
        self.row = Some(row);
    }

    pub(super) fn edit_cell(&mut self, row: u32, grid_column: usize, text: &str) {
        self.editing = Some((row, grid_column, text.into()));
    }

    pub(super) fn found(&self) -> usize {
        self.hits.len()
    }

    pub(super) fn previewed_cells(&self) -> Option<Result<usize, String>> {
        self.preview.as_ref().map(|p| p.outcome.as_ref().map(Vec::len).map_err(Clone::clone))
    }
}

#[test]
fn symbol_drafts_survive_refresh_until_the_selection_changes() {
    let mut state = SymbolsState::default();
    let first = Symbol::ram("first", "One", 0, DataMode::U8);
    let second = Symbol::ram("second", "Two", 1, DataMode::U8);
    sync_symbol_form(&mut state, "p", Some(&first), 1);
    state.fill("Draft", SymbolKind::Ram, "0", DataMode::U8);
    sync_symbol_form(&mut state, "p", Some(&first), 2);
    assert!(state.dirty);
    assert_eq!(state.form.name, "Draft");
    sync_symbol_form(&mut state, "p", Some(&second), 2);
    assert!(!state.dirty);
    assert_eq!(state.form.name, "Two");
}
