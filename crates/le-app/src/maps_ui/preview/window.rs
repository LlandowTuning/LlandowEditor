//! The preview window: the reading of the selection, and its table, 2D, 3D
//! and slices views, drawn by the same code as a map window.

use eframe::egui::{self, DragValue, RichText, Ui};
use le_core::maps::{Along, MapDef};
use le_core::project::Project;
use le_core::{DataMode, Image};

use super::{Source, Table, left_out};
use crate::app::document::ImageSession;
use crate::grid::HexGrid;
use crate::maps_ui::props::MapForm;
use crate::maps_ui::{MapsUi, default_pack, element_of, views};

/// The most lines of the slices view, one to each of its colours.
const SLICES: usize = 8;
/// The most columns the table draws. A row of thousands is not readable and
/// would be laid out on every frame.
const TABLE_COLUMNS: usize = 256;
/// How the 3D view is turned at first, and again after "Reset view".
const CAMERA: views::Camera = views::Camera::turned(0.6, 0.6);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tab {
    Table,
    Curve,
    Surface,
    Slices,
}

pub(crate) struct Preview {
    /// The image the selection was made in: another one closes the preview.
    document: (ImageSession, usize),
    pub(crate) source: Source,
    pub(crate) storage: DataMode,
    pub(crate) signed: bool,
    pub(crate) columns: usize,
    factor: f64,
    offset: f64,
    unit: String,
    pub(crate) tab: Tab,
    along: Along,
    /// The cell marked in the graphs.
    cursor: (usize, usize),
    first_slice: usize,
    camera: views::Camera,
    /// The shown bytes, gathered again only after an edit or a new width.
    bytes: Option<(u64, usize, Image)>,
}

impl Preview {
    fn new(grid: &HexGrid) -> Preview {
        // The shape the new-map form would suggest for this selection.
        let suggested = MapForm::from_grid(grid, "").columns as usize;
        let view = &grid.view;
        let (factor, offset) = if view.scaled() { (view.factor, view.offset) } else { (1.0, 0.0) };
        Preview {
            document: (grid.session, grid.element_index),
            source: Source::new(&grid.target_ranges()),
            storage: view.mode,
            signed: view.signed,
            columns: suggested,
            factor,
            offset,
            unit: view.unit.clone(),
            tab: Tab::Table,
            along: Along::Rows,
            cursor: (0, 0),
            first_slice: 0,
            camera: CAMERA,
            bytes: None,
        }
    }

    pub(crate) fn table(&self) -> Table {
        self.source.table(self.storage.width(), self.columns)
    }

    /// Another width keeps the bytes of a row, so the rows stay where they are.
    pub(crate) fn set_storage(&mut self, storage: DataMode) {
        let row = self.table().columns * self.storage.width();
        self.columns = (row / storage.width()).max(1);
        self.storage = storage;
    }

    /// The definition the views read the gathered bytes with. It is never saved.
    pub(crate) fn shape(&self, address: u64, element: &str, name: &str) -> MapDef {
        let t = self.table();
        let mut map = MapDef::new(name, element, address, t.columns as u32, t.rows as u32, self.storage);
        map.signed = self.signed && !self.storage.is_float();
        map.factor = self.factor;
        map.offset = self.offset;
        map.unit = self.unit.clone();
        map
    }

    /// The map "Define as map" hands to the new-map form, or why there is none.
    pub(crate) fn definition(&self, element: &str) -> Result<MapDef, String> {
        let (address, gap) = self.source.place(self.storage.width(), self.columns)?;
        let mut map = self.shape(address, element, &format!("Map at {address:X}"));
        map.row_stride = gap;
        Ok(map)
    }

    fn image(&mut self, grid: &HexGrid) -> &Image {
        let width = self.storage.width();
        let revision = grid.image.revision();
        if self.bytes.as_ref().is_none_or(|(r, w, _)| (*r, *w) != (revision, width)) {
            let now = self.source.gather(grid.image.data(), width);
            let was = self.source.gather(grid.image.original(), width);
            let image = Image::with_baseline(was, now.clone()).unwrap_or_else(|| Image::new(now));
            self.bytes = Some((revision, width, image));
        }
        &self.bytes.as_ref().expect("gathered above").2
    }

    fn reading(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let float = self.storage.is_float();
            let width = self.storage.width();
            let hilo = self.storage.is_hilo();
            let of = |width: usize, float: bool, hilo: bool| match (width, float, hilo) {
                (1, ..) => DataMode::U8,
                (2, _, true) => DataMode::U16HiLo,
                (2, _, false) => DataMode::U16LoHi,
                (_, false, true) => DataMode::U32HiLo,
                (_, false, false) => DataMode::U32LoHi,
                (_, true, true) => DataMode::F32HiLo,
                (_, true, false) => DataMode::F32LoHi,
            };
            for (text, w, f) in [("8 bit", 1, false), ("16 bit", 2, false), ("32 bit", 4, false), ("Float", 4, true)] {
                if ui.selectable_label(width == w && float == f, text).clicked() {
                    self.set_storage(of(w, f, hilo));
                }
            }
            ui.separator();
            ui.add_enabled_ui(width > 1, |ui| {
                for (text, order) in [("HiLo", true), ("LoHi", false)] {
                    if ui.selectable_label(width > 1 && hilo == order, text).clicked() {
                        self.storage = of(width, float, order);
                    }
                }
            });
            ui.separator();
            ui.add_enabled(!float, egui::Checkbox::new(&mut self.signed, "Signed"));
            ui.separator();
            ui.label("Columns");
            let t = self.table();
            let cells = t.rows * t.columns + t.partial;
            let mut columns = t.columns;
            if ui.add(DragValue::new(&mut columns).range(1..=cells.max(1))).changed() {
                self.columns = columns;
            }
        });
    }

    fn views(&mut self, ui: &mut Ui, grid: &HexGrid) {
        let t = self.table();
        if t.rows == 0 {
            ui.label(format!("The selection is smaller than one {}-bit value.", self.storage.width() * 8));
            return;
        }
        self.cursor = (self.cursor.0.min(t.rows - 1), self.cursor.1.min(t.columns - 1));
        // A single row or column is drawn along itself.
        let along = if t.rows == 1 {
            Along::Rows
        } else if t.columns == 1 {
            Along::Columns
        } else {
            self.along
        };
        let (lines, what) = if along == Along::Rows { (t.rows, "Row") } else { (t.columns, "Column") };
        if matches!(self.tab, Tab::Curve | Tab::Slices) {
            ui.horizontal(|ui| {
                ui.add_enabled_ui(t.rows > 1 && t.columns > 1, |ui| {
                    ui.selectable_value(&mut self.along, Along::Rows, "Rows");
                    ui.selectable_value(&mut self.along, Along::Columns, "Columns");
                });
                ui.separator();
                let at = match (self.tab, along) {
                    (Tab::Slices, _) => &mut self.first_slice,
                    (_, Along::Rows) => &mut self.cursor.0,
                    (_, Along::Columns) => &mut self.cursor.1,
                };
                *at = (*at).min(lines - 1);
                let label = if self.tab == Tab::Slices { format!("From {}", what.to_lowercase()) } else { what.to_string() };
                ui.label(label);
                let mut number = *at + 1;
                if ui.add(DragValue::new(&mut number).range(1..=lines)).changed() {
                    *at = number - 1;
                }
                ui.weak(format!("of {lines}"));
            });
        }
        let map = self.shape(0, "", "Preview");
        let (tab, cursor, first) = (self.tab, self.cursor, self.first_slice.min(lines - 1));
        match tab {
            Tab::Table => self.values(ui, grid, &map),
            Tab::Surface => {
                if t.rows > 1 && t.columns > 1 {
                    ui.horizontal(|ui| self.camera.controls(ui, CAMERA));
                }
                let mut camera = self.camera;
                views::surface_look(ui, &map, self.image(grid), &mut camera, cursor);
                self.camera = camera;
            }
            Tab::Curve => {
                // Looking only: a drag is not taken up.
                let action = views::plot_curve(ui, &map, self.image(grid), along, cursor, &|_, _| false, &mut None, None, None);
                if let views::Action::Pick { cell, .. } = action {
                    self.cursor = cell;
                }
            }
            Tab::Slices => {
                let chosen: Vec<usize> = (first..lines.min(first + SLICES)).collect();
                views::slices(ui, &map, self.image(grid), along, &chosen, None, None);
            }
        }
    }

    /// The values, each row after its address in the file. Only the rows in
    /// sight are laid out.
    fn values(&mut self, ui: &mut Ui, grid: &HexGrid, map: &MapDef) {
        let width = self.storage.width();
        let (rows, columns) = (map.rows as usize, map.columns as usize);
        let drawn = columns.min(TABLE_COLUMNS);
        if drawn < columns {
            ui.weak(format!("The table draws the first {TABLE_COLUMNS} columns of {columns}."));
        }
        self.image(grid);
        let (source, image) = (&self.source, &self.bytes.as_ref().expect("gathered above").2);
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        egui::ScrollArea::both().auto_shrink(false).show_rows(ui, height, rows, |ui, shown| {
            for r in shown {
                let at = source.offset_of(width, r * columns).unwrap_or(0);
                let mut line = format!("{at:08X} ");
                for c in 0..drawn {
                    let value = map.value_at(image, r, c).map_or_else(|| "-".to_string(), number);
                    line.push_str(&format!(" {value:>10}"));
                }
                ui.add(egui::Label::new(RichText::new(line).monospace()).wrap_mode(egui::TextWrapMode::Extend));
            }
        });
    }
}

/// A value without trailing zeros, at most 4 decimals.
fn number(v: f64) -> String {
    if v.fract() == 0.0 || v.abs() >= 100_000.0 {
        return format!("{v:.0}");
    }
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

impl MapsUi {
    /// Open the preview on the hex view's selection, in place of an open one.
    pub(crate) fn preview_selection(&mut self, grid: &HexGrid) {
        if grid.has_selection() {
            self.preview = Some(Box::new(Preview::new(grid)));
        }
    }

    pub(crate) fn preview_window(&mut self, ctx: &egui::Context, project: Option<&Project>, grid: &HexGrid) {
        let Some(mut p) = self.preview.take() else { return };
        if p.document != (grid.session, grid.element_index) {
            return;
        }
        let mut open = true;
        let mut define = false;
        egui::Window::new("Preview selection").open(&mut open).default_size([680.0, 460.0]).show(ctx, |ui| {
            p.reading(ui);
            let t = p.table();
            ui.weak(format!("{} bytes selected · {} rows × {} columns", p.source.selected, t.rows, t.columns));
            for note in left_out(&t, p.storage) {
                ui.colored_label(ui.visuals().warn_fg_color, note);
            }
            ui.horizontal(|ui| {
                for (tab, text) in [(Tab::Table, "Table"), (Tab::Curve, "2D"), (Tab::Surface, "3D"), (Tab::Slices, "Slices")] {
                    ui.selectable_value(&mut p.tab, tab, text);
                }
                ui.separator();
                let place = p.source.place(p.storage.width(), p.columns);
                let why = match (project, &place) {
                    (None, _) => Some("Maps are kept in a project: open or create one to define maps.".to_string()),
                    (Some(project), _) if !project.is_writable() => Some("This project is open read-only.".to_string()),
                    (_, Err(e)) => Some(e.clone()),
                    _ => None,
                };
                let button = ui.add_enabled(why.is_none(), egui::Button::new("Define as map"));
                let button = match &why {
                    Some(why) => button.on_disabled_hover_text(why),
                    None => button.on_hover_text("Open the new-map form with this shape"),
                };
                define = button.clicked();
            });
            p.views(ui, grid);
        });
        if define && let Some(project) = project {
            match p.definition(&element_of(project)) {
                Ok(map) => {
                    let mut form = MapForm::edit(&map);
                    form.editing = None;
                    form.selected = map.cells();
                    form.pack = default_pack(project).map(|p| p.pack_id.clone());
                    form.select_next = self.define_next;
                    self.form = Some(form);
                    self.focus = None;
                    return;
                }
                Err(e) => self.problem = Some(e),
            }
        }
        if open {
            self.preview = Some(p);
        }
    }
}
