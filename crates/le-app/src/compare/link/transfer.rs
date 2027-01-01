//! The Transfer values box: the choices a map copy is made with, and the box
//! that asks for them.
//!
//! Clicking a map copy arrow in the bar (`Cmd::TransferValues`) opens the box
//! before anything is written; Shift while clicking skips it and repeats the
//! last choices ([`TransferSettings`] are kept in `Link::settings` for the
//! session). The box is drawn by [`transfer_box`] in the window the click was
//! made in, and talks to the link only through commands:
//!
//! * `Cmd::TransferEdit(settings)`: a choice changed;
//! * `Cmd::Transfer(how)`: the Values as choice (Difference, Percent, Absolute),
//!   the same one the bar's drop-down sets;
//! * `Cmd::TransferApply(into, settings)`: OK. The windows carry it out, since
//!   the receiving project may get the map's definition ([`crate::windows`]);
//! * `Cmd::TransferCancel`: close, write nothing.
//!
//! What the choices mean (the arithmetic is in `le_core::transfer`, the glue in
//! `copy_map.rs`):
//!
//! * **Difference / Percent** are relative to each project's *own Original*: the
//!   target's Original plus what the source changed against its own Original, or
//!   times the ratio it changed by. Both files must have a matching Original.
//! * **Absolute** writes the source's values. With **Even unchanged** every cell
//!   is written; without, only cells the source changed against its Original.
//! * **Transfer nothing** writes no values (only the structure, if ticked).
//! * **Only where source > target / < target** keep, cell by cell, those where
//!   the source's value is above (below) the target's current value. With both
//!   ticked, cells that differ. Neither: no filter. Axes are never written by a
//!   value transfer, so the Axis column is shown disabled.
//! * **Transfer map structure** gives the receiving project the map's
//!   definition when it has none at that place (between two separate projects
//!   only; versions of one project share their maps). An existing definition is
//!   left as it is. **With folder** keeps the source's folder on a new one.
//!
//! The independent Compare panes use the same ID-based transfer as the map
//! lists. A project editor can also use a partner chosen in Compare maps.
//! Both paths check that the documents and alignment still match the review.
//!
//! [`plan_options`] turns the choices into `le_core::transfer::Options`; it is
//! pure so it is tested without a window.

use eframe::egui::{self, RichText};
use le_core::transfer::{Mode, Options};

use super::bar::heading;
use super::{Cmd, ImageSession, Link, Pane, Project, SideKey, Tools, Transfer, View};
use crate::grid::HexGrid;

/// What the bar's Values as choice and the box's choices make of one map's
/// options: `(options, needs the source's Original)`.
///
/// Difference and Percent always need the Originals. Absolute needs the
/// source's only when it writes just the cells the source changed (cells are
/// told apart by comparing against that Original).
pub fn plan_options(how: Transfer, settings: &TransferSettings) -> (Options, bool) {
    let mode = match how {
        Transfer::Absolute => Mode::Absolute,
        Transfer::Difference => Mode::Difference,
        Transfer::Percent => Mode::Percent,
    };
    let mut options = Options::new(mode).only(settings.only_above, settings.only_below);
    options.all_cells = mode == Mode::Absolute && settings.even_unchanged;
    let needs_original = mode != Mode::Absolute || !settings.even_unchanged;
    (options, needs_original)
}

/// The choices of the Transfer values box, kept in the link for the session so
/// that a click with Shift can repeat them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferSettings {
    /// Write the map's values (off: "Transfer nothing", for structure only).
    pub values: bool,
    /// With Absolute: write every cell, not only those the source changed.
    pub even_unchanged: bool,
    /// Only cells where the source is above the target.
    pub only_above: bool,
    /// Only cells where the source is below the target.
    pub only_below: bool,
    /// The receiving project gets the map's definition (between two projects).
    pub structure: bool,
    /// A definition made there keeps the source's folder.
    pub folder: bool,
}

impl Default for TransferSettings {
    fn default() -> Self {
        TransferSettings { values: true, even_unchanged: true, only_above: false, only_below: false, structure: false, folder: true }
    }
}

/// The open Transfer values box: what it is about, and its choices.
#[derive(Clone, Debug, PartialEq)]
pub struct TransferBox {
    /// The side written into.
    pub into: usize,
    /// The maps carried over, by name.
    pub maps: Vec<String>,
    /// Names of the two sides, for the first line.
    pub from_name: String,
    pub into_name: String,
    /// The two sides are separate projects: a definition can be transferred.
    pub can_structure: bool,
    pub settings: TransferSettings,
    /// A Compare arrow is a one-map selection. Only a project editor's own
    /// arrow uses its cursor, and only while it still identifies the same map.
    pub picks: Vec<String>,
    stamp: std::sync::Arc<TransferStamp>,
}

#[derive(Clone, Debug, PartialEq)]
struct TransferStamp {
    windows: [u64; 2],
    offset: i64,
    images: [(ImageSession, u64, usize); 2],
    definitions: Option<[SideKey; 2]>,
    source: Option<ArrowMap>,
}

#[derive(Clone, Debug, PartialEq)]
struct ArrowMap {
    pack: String,
    id: String,
    cursor: usize,
    shift: i64,
}

impl TransferStamp {
    fn capture(link: &Link, panes: &[Pane; 2], source: Option<ArrowMap>) -> Self {
        Self {
            windows: link.windows,
            offset: link.offset,
            images: std::array::from_fn(|i| {
                let grid = &panes[i].grid;
                (grid.session, grid.image.revision(), grid.element_index)
            }),
            definitions: link.definition_keys.clone(),
            source,
        }
    }
}

impl TransferBox {
    /// Use the project grids for identity, even when the user picked the map
    /// in a Compare pane with its own cursor and private image session.
    pub(crate) fn still_current(&self, link: &Link, projects: [&Project; 2], grids: [&HexGrid; 2], tools: Option<&Tools>) -> bool {
        let stamp = &self.stamp;
        let Some(keys) = &stamp.definitions else { return false };
        if stamp.windows != link.windows
            || stamp.offset != link.offset
            || !(0..2).all(|i| {
                let g = grids[i];
                stamp.images[i] == (g.session, g.image.revision(), g.element_index) && keys[i].matches(projects[i], None)
            })
        {
            return false;
        }
        let Some(source) = &stamp.source else { return !self.picks.is_empty() };
        let from = 1 - self.into;
        let grid = grids[from];
        let at = source.cursor;
        let Some(element) = projects[from].manifest().elements.get(grid.element_index) else { return false };
        let Some((pack, _)) = projects[from].pack_list().find(|(pack, on)| *on && pack.pack_id == source.pack) else { return false };
        let Some(map) = pack.map(&source.id) else { return false };
        if map.element_id != element.element_id || !map.contains_cell_byte(at) || (self.picks.is_empty() && grid.cursor != at) {
            return false;
        }
        // A different partner in Compare maps must not redirect an aligned
        // arrow, or change the destination of a reviewed editor transfer.
        let shift = tools.and_then(|t| t.map_under(from, at, grid.view.mode.width())).map_or(link.shift(from), |(_, s, _)| s);
        if shift != source.shift {
            return false;
        }
        // A cursor on two overlapping maps does not uniquely select a donor.
        let mut labels = grid.map_labels.iter().filter(|l| l.contains(at));
        labels.next().is_some_and(|l| l.pack_id == source.pack && l.map_id == source.id) && labels.next().is_none()
    }
}

impl Link {
    /// Open the Transfer values box for the map under the cursor of the side
    /// copied from. A map the target has no definition of is still offered:
    /// the box can transfer its structure.
    pub(in crate::compare) fn open_transfer(&mut self, into: usize, panes: &[Pane; 2], compare: Option<&HexGrid>, tools: Option<&Tools>) {
        self.dialog = None;
        self.dialog_at = None;
        let from = 1 - into;
        if !panes[into].writable {
            self.note = Some(format!("{} is read-only, so nothing can be copied into it.", panes[into].title));
            return;
        }
        let grid = compare.unwrap_or(panes[from].grid);
        let mut maps = grid.map_labels.iter().filter(|l| l.contains(grid.cursor));
        let Some(label) = maps.next() else {
            self.note = Some(format!("Nothing to copy: put the cursor in a map of {} first", panes[from].title));
            return;
        };
        if maps.next().is_some() {
            self.note = Some("Several definitions overlap. Select the intended map in Compare maps.".into());
            return;
        }
        let mut settings = self.settings.clone();
        settings.structure &= self.separate;
        let shift = tools.and_then(|t| t.map_under(from, grid.cursor, grid.view.mode.width())).map_or(self.shift(from), |(_, s, _)| s);
        let source = ArrowMap { pack: label.pack_id.clone(), id: label.map_id.clone(), cursor: grid.cursor, shift };
        self.dialog = Some(TransferBox {
            into,
            maps: vec![label.text.clone()],
            from_name: panes[from].title.clone(),
            into_name: panes[into].title.clone(),
            can_structure: self.separate,
            settings,
            picks: if compare.is_some() { vec![label.map_id.clone()] } else { Vec::new() },
            stamp: TransferStamp::capture(self, panes, Some(source)).into(),
        });
    }

    /// Open the box for the maps selected in a map list: `picks` are `(map
    /// ID, name)` in the project of the side copied from (the one that is not
    /// `into`). Nothing is written until the box's OK. Refuses a read-only
    /// target, and an empty selection, with a note.
    pub fn open_transfer_maps(&mut self, into: usize, picks: Vec<(String, String)>, panes: &[Pane; 2]) {
        self.dialog = None;
        self.dialog_at = None;
        let from = 1 - into;
        if !panes[into].writable {
            self.note = Some(format!("{} is read-only, so nothing can be copied into it.", panes[into].title));
            return;
        }
        if picks.is_empty() {
            self.note = Some(format!("Nothing to transfer: select maps in the list of {} first", panes[from].title));
            return;
        }
        let mut settings = self.settings.clone();
        settings.structure &= self.separate;
        let (ids, names) = picks.into_iter().unzip();
        self.dialog = Some(TransferBox {
            into,
            maps: names,
            from_name: panes[from].title.clone(),
            into_name: panes[into].title.clone(),
            can_structure: self.separate,
            settings,
            picks: ids,
            stamp: TransferStamp::capture(self, panes, None).into(),
        });
        // The caller says in which window the box is shown (`dialog_at`).
    }
}

/// The Transfer values box, over the window the bar is in. Its choices go back
/// as commands: `TransferEdit` as they change, then `TransferApply` or
/// `TransferCancel`. With several maps it is the Transfer selected maps box.
pub fn transfer_box(ctx: &egui::Context, view: &View) -> Vec<Cmd> {
    use le_ui::dialog;
    let Some(open) = &view.dialog else { return Vec::new() };
    let mut cmds = Vec::new();
    let mut s = open.settings.clone();
    let many = open.maps.len() > 1;
    let title = if many { "Transfer selected maps" } else { "Transfer values" };
    let what = if many { format!("{} maps", open.maps.len()) } else { open.maps[0].clone() };
    let (from, to) = (["A", "B"][1 - open.into.min(1)], ["A", "B"][open.into.min(1)]);
    let mut ok = false;
    let modal = dialog::modal(ctx, egui::Id::unique(("transfer-values-box", ctx.viewport_id()))).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.spacing_mut().item_spacing.y = 6.0;
        dialog::heading(ui, title);
        ui.label(format!("{what}, from {from} ({}) to {to} ({})", open.from_name, open.into_name));
        ui.label(RichText::new("Changes are relative to each project's own Original").color(crate::theme::pal().muted));
        ui.separator();
        let mut how = view.transfer;
        let mode = |ui: &mut egui::Ui, label: &str, chosen: bool, tip: &str| -> bool {
            let r = ui.radio(chosen, label).on_hover_text(tip);
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, chosen, label));
            r.clicked()
        };
        let current = if s.values { Some(view.transfer) } else { None };
        if mode(
            ui,
            "Difference",
            current == Some(Transfer::Difference),
            "The target's Original plus what the source changed against its own Original",
        ) {
            s.values = true;
            how = Transfer::Difference;
        }
        if mode(ui, "Percent", current == Some(Transfer::Percent), "The target's Original times the ratio the source changed by") {
            s.values = true;
            how = Transfer::Percent;
        }
        if mode(ui, "Absolute", current == Some(Transfer::Absolute), "The source's values as they are") {
            s.values = true;
            how = Transfer::Absolute;
        }
        ui.add_enabled_ui(s.values && how == Transfer::Absolute, |ui| {
            ui.indent("transfer-even", |ui| {
                let r = ui
                    .checkbox(&mut s.even_unchanged, "Even unchanged")
                    .on_hover_text("Write every cell of the map. Off: only the cells the source changed against its own Original.");
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, open.settings.even_unchanged, "Even unchanged"));
            });
        });
        if mode(
            ui,
            "Transfer nothing",
            current.is_none(),
            "Write no values. With the structure ticked, only the map's definition is transferred",
        ) {
            s.values = false;
        }
        ui.separator();
        egui::Grid::new("transfer-filters").num_columns(2).spacing([24.0, 4.0]).show(ui, |ui| {
            heading(ui, "Map");
            heading(ui, "Axis");
            ui.end_row();
            let no_axes = "Axes are not transferred: a value transfer never writes an axis";
            ui.add_enabled_ui(s.values, |ui| {
                let r = ui
                    .checkbox(&mut s.only_above, "Only where source > target")
                    .on_hover_text("Write only the cells where the source's value is above the target's");
                r.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::CheckBox,
                        s.values,
                        open.settings.only_above,
                        "Map: only where source above target",
                    )
                });
            });
            ui.add_enabled_ui(false, |ui| {
                let mut off = false;
                let r = ui.checkbox(&mut off, "Only where source > target").on_disabled_hover_text(no_axes);
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, false, false, "Axis: only where source above target"));
            });
            ui.end_row();
            ui.add_enabled_ui(s.values, |ui| {
                let r = ui
                    .checkbox(&mut s.only_below, "Only where source < target")
                    .on_hover_text("Write only the cells where the source's value is below the target's");
                r.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::CheckBox,
                        s.values,
                        open.settings.only_below,
                        "Map: only where source below target",
                    )
                });
            });
            ui.add_enabled_ui(false, |ui| {
                let mut off = false;
                let r = ui.checkbox(&mut off, "Only where source < target").on_disabled_hover_text(no_axes);
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, false, false, "Axis: only where source below target"));
            });
            ui.end_row();
        });
        ui.separator();
        ui.add_enabled_ui(open.can_structure, |ui| {
            let r = ui
                .checkbox(&mut s.structure, "Transfer map structure")
                .on_hover_text(
                    "The receiving project gets the map's definition, made where it has none. An existing definition is left as it is.",
                )
                .on_disabled_hover_text("Only between two separate projects: two versions of one project share their maps");
            r.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::CheckBox, open.can_structure, open.settings.structure, "Transfer map structure")
            });
            ui.add_enabled_ui(s.structure, |ui| {
                ui.indent("transfer-folder", |ui| {
                    let r = ui
                        .checkbox(&mut s.folder, "with folder")
                        .on_hover_text("A definition made there keeps the folder the source has it in");
                    r.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::CheckBox, true, open.settings.folder, "Transfer map structure with folder")
                    });
                });
            });
        });
        dialog::actions(ui, |ui| {
            if dialog::secondary(ui, "Cancel", true).clicked() {
                cmds.push(Cmd::TransferCancel);
            }
            ok = dialog::primary(ui, "OK", s.values || s.structure).clicked();
        });
        if how != view.transfer {
            cmds.push(Cmd::Transfer(how));
        }
    });
    if s != open.settings {
        cmds.insert(0, Cmd::TransferEdit(s.clone()));
    }
    if ok {
        cmds.push(Cmd::TransferApply(open.into, s));
    } else if modal.should_close() && !cmds.contains(&Cmd::TransferCancel) {
        cmds.push(Cmd::TransferCancel);
    }
    cmds
}
