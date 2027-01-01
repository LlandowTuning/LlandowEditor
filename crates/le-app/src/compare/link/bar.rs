//! The connect bar: how a link is shown and driven, in its three places.
//!
//! The bar is laid out as WinOLS's connect bar is, with this app's own
//! pictograms and the theme's colours: **Connect**, **Offset**, **Find**,
//! **Tolerance**, **Result**, **Copy**, **Differences** and **Maps**, each under
//! a bold heading, with a thin line between groups. Each search and each copy is
//! three controls: an arrow into one file, a pictogram of what it is about, an
//! arrow into the other.
//!
//! It is drawn by [`bar`] in three places, told apart by [`Place`]:
//!
//! * `Place::Window`: a wrapped row above a linked project's hex view (the other
//!   project is in another window);
//! * `Place::Stacked`: a row between the two panes of the compare window (A above
//!   B), arrows pointing up and down, drawn by `bar_between`;
//! * `Place::SideBySide`: a column between the panes, arrows pointing left and
//!   right, centred, in a vertical scroll area owned by the compare window.
//!
//! The bar only reads a [`View`] (a snapshot of the link as one window sees it)
//! and returns [`Cmd`]s; [`Link::command`](super::Link::command) does the work.
//! The rules it applies:
//!
//! * every button is at least 22 px square at normal text size (`kit::mini_width`),
//!   more with the Text size setting;
//! * an arrow that cannot apply now (no selection, cursor not in a map, read-only
//!   target) is greyed and its tooltip says why (`View::lacks`, `View::can_write`);
//! * with Find on, search arrows are coloured by `View::found` (see `find.rs`);
//! * the map copy arrow opens the Transfer values box instead of copying
//!   (`transfer.rs`), unless Shift is held, which repeats the last choices;
//! * accessibility names are unique within a window and kept stable: the tick
//!   boxes keep the names of the buttons they replaced.

use eframe::egui::{self, RichText};

use super::{Cmd, CopyWhat, DiffStep, Place, Transfer, View, What, fmt_offset, parse_offset};

/// The headings of the bar: semibold, in the normal ink.
pub(super) fn heading(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let size = 13.0 * le_ui::ribbon::scale();
    ui.label(RichText::new(text).font(crate::chrome::semibold(size)).color(crate::theme::pal().ink))
}

/// A tick box that stands as a heading (WinOLS: Connect, Find, Copy). `name` is
/// what assistive technology calls it.
fn tick(ui: &mut egui::Ui, on: bool, text: &str, name: &str, tip: &str) -> bool {
    let mut value = on;
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().interact_size.y = crate::kit::mini_width();
            ui.spacing_mut().icon_width = 16.0;
            let text = RichText::new(text).font(crate::chrome::semibold(13.0 * le_ui::ribbon::scale())).color(crate::theme::pal().ink);
            ui.add(egui::Checkbox::new(&mut value, text))
        })
        .inner;
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, name));
    response.on_hover_text(tip).clicked()
}

/// A group of the bar: its heading, then its controls, then a line. A column
/// centres controls below their heading; the horizontal toolbar keeps each
/// heading inline with its controls.
fn group(
    ui: &mut egui::Ui,
    column: bool,
    cmds: &mut Vec<Cmd>,
    head: impl FnOnce(&mut egui::Ui, &mut Vec<Cmd>),
    body: impl FnOnce(&mut egui::Ui, &mut Vec<Cmd>),
) {
    if column {
        ui.vertical_centered(|ui| head(ui, cmds));
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
            body(ui, cmds);
        });
        ui.separator();
    } else {
        head(ui, cmds);
        body(ui, cmds);
        crate::kit::divider(ui);
    }
}

fn titled(ui: &mut egui::Ui, column: bool, cmds: &mut Vec<Cmd>, caption: &str, body: impl FnOnce(&mut egui::Ui, &mut Vec<Cmd>)) {
    group(ui, column, cmds, |ui, _| _ = heading(ui, caption), body);
}

const CONNECT_TIP: &str = "Connect: scroll, cursor and 2D view move together in both files, at the offset";
const OVERLAY_TIP: &str =
    "Colour each file against the other one: cells higher or lower, and its curve in the 2D view. Off: each file against its own original.";
const FIND_TIP: &str = "Find: work out what each search would find, in both directions, as the cursor, selection or offset changes, and colour the arrows: red where places are found, green where the files are lined up at one. The offset is not moved. Off: the arrows stay plain, and a click still searches.";

fn connect_tick(ui: &mut egui::Ui, view: &View, cmds: &mut Vec<Cmd>) {
    if tick(ui, view.connect, "Connect", "Connect", CONNECT_TIP) {
        cmds.push(Cmd::Connect);
    }
}

fn overlay_button(ui: &mut egui::Ui, view: &View, cmds: &mut Vec<Cmd>) {
    if crate::kit::mini(ui, crate::chrome::icon::DIFF, "Colour against the other file", view.overlay, true)
        .on_hover_text(OVERLAY_TIP)
        .clicked()
    {
        cmds.push(Cmd::Overlay);
    }
}

fn find_tick(ui: &mut egui::Ui, view: &View, cmds: &mut Vec<Cmd>) {
    if tick(ui, view.auto, "Find", "Search as the cursor moves", FIND_TIP) {
        cmds.push(Cmd::Auto);
    }
}

fn copy_tick(ui: &mut egui::Ui, view: &View, cmds: &mut Vec<Cmd>) {
    let tip = "Automatically copy new selections made in this view to the other file. Existing selections are left alone.";
    if tick(ui, view.auto_copy, "Copy", "Copy a selection as it is made", tip) {
        cmds.push(Cmd::AutoCopy);
    }
}

fn nudge_button(ui: &mut egui::Ui, step: i64, cmds: &mut Vec<Cmd>) {
    use crate::chrome::icon;
    let (mark, label, tip) = if step < 0 { (icon::REMOVE, "−", "One cell less") } else { (icon::ADD, "+", "One cell more") };
    if crate::kit::mini(ui, mark, label, false, true).on_hover_text(tip).clicked() {
        cmds.push(Cmd::Nudge(step));
    }
}

fn at_cursor_button(ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
    if crate::kit::small_command(ui, crate::chrome::icon::GOTO, "At cursor")
        .on_hover_text("At cursor: set the offset so the two cursors line up")
        .clicked()
    {
        cmds.push(Cmd::AtCursor);
    }
}

/// The text of the Result group, and the places found and in use.
fn result_text(view: &View, column: bool) -> (String, usize, usize) {
    let (at, n) = view.result.map_or((0, view.candidates.len()), |(i, n, _)| (i + 1, n));
    if view.searching {
        // The places of the search before are no longer the ones asked for.
        return ("searching…".to_string(), 0, 0);
    }
    let text = match view.result {
        Some((i, n, score)) if column => format!("{}/{n} {:.0}%", i + 1, score * 100.0),
        Some((i, n, score)) => format!("{} of {n} · {:.0} %", i + 1, score * 100.0),
        None if n > 0 => format!("{n} found"),
        None => "none".to_string(),
    };
    (text, at, n)
}

fn result_buttons(ui: &mut egui::Ui, text: Option<RichText>, at: usize, n: usize, cmds: &mut Vec<Cmd>) {
    use crate::chrome::icon;
    use crate::kit::mini;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        if mini(ui, icon::BACK, "Previous place found", false, n > 1 && at > 1)
            .on_hover_text("The previous place the search found")
            .clicked()
        {
            cmds.push(Cmd::Result(-1));
        }
        if let Some(text) = text {
            ui.label(text).on_hover_text("Result: the place in use among those the search found, and how well it agrees");
        }
        if mini(ui, icon::NEXT, "Next place found", false, n > 1 && at < n).on_hover_text("The next place the search found").clicked() {
            cmds.push(Cmd::Result(1));
        }
    });
}

/// The changes of each side against its own original, and the differences
/// between the files, as rows of first, previous, next and last. The top file's
/// own changes, then the files, then the bottom file's.
fn difference_rows(ui: &mut egui::Ui, view: &View, cmds: &mut Vec<Cmd>, column: bool) {
    use crate::chrome::icon;
    use crate::kit::mini;
    let steps = [
        (icon::UP, "First", DiffStep::First),
        (icon::BACK, "Previous", DiffStep::Prev),
        (icon::NEXT, "Next", DiffStep::Next),
        (icon::DOWN, "Last", DiffStep::Last),
    ];
    let p = crate::theme::pal();
    let [top, bottom] = view.destinations();
    let rows: [Option<usize>; 3] = [Some(top), None, Some(bottom)];
    for own in rows {
        row(ui, column, 4, |ui| {
            if !column {
                match own {
                    Some(s) => crate::kit::side_badge(ui, ["A", "B"][s], false),
                    None => {
                        let count = match view.differences {
                            0 => "-".to_string(),
                            n => n.to_string(),
                        };
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, count, crate::chrome::semibold(11.0), p.ink);
                        resp.on_hover_text("Runs of bytes that differ between the two files at this offset");
                    }
                }
            }
            for (mark, word, step) in steps {
                match own {
                    Some(s) => {
                        let letter = ["A", "B"][s];
                        let name = format!("{word} change in {letter}");
                        let tip = format!("{word} of {}'s own changes against its original", view.side_name(s));
                        if mini(ui, mark, &name, false, true).on_hover_text(tip).clicked() {
                            cmds.push(Cmd::Own(s, step));
                        }
                    }
                    None => {
                        let name = format!("{word} difference");
                        if mini(ui, mark, &name, false, view.differences > 0)
                            .on_hover_text(format!("{name} between the two files"))
                            .clicked()
                        {
                            cmds.push(Cmd::Between(step));
                        }
                    }
                }
            }
        });
    }
}

fn maps_buttons(ui: &mut egui::Ui, column: bool, cmds: &mut Vec<Cmd>) {
    use crate::chrome::icon;
    use crate::kit::{mini, small_command};
    let maps = "Maps: list this project's maps, which changed, where each is in the other project, and how they differ. Import changes, from there, writes into the other project as absolute, difference or percent.";
    let stop = "Stop comparing: unlink the two windows. Both projects stay open.";
    if column {
        row(ui, true, 2, |ui| {
            if mini(ui, icon::LIST, "Maps…", false, true).on_hover_text(maps).clicked() {
                cmds.push(Cmd::Maps);
            }
            if mini(ui, icon::CLOSE, "Stop comparing", false, true).on_hover_text(stop).clicked() {
                cmds.push(Cmd::Unlink);
            }
        });
    } else {
        if small_command(ui, icon::LIST, "Maps…").on_hover_text(maps).clicked() {
            cmds.push(Cmd::Maps);
        }
        if small_command(ui, icon::CLOSE, "Stop comparing").on_hover_text(stop).clicked() {
            cmds.push(Cmd::Unlink);
        }
    }
}

/// The bar between the two files when A is above B, laid out as WinOLS's
/// connect bar is: each search and each copy is a small column, an arrow up
/// (into A), what it is about, an arrow down (into B).
fn bar_between(ui: &mut egui::Ui, view: &mut View) -> Vec<Cmd> {
    let p = crate::theme::pal();
    let mut cmds = Vec::new();
    // A section: its controls, then a line.
    fn part(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
            body(ui);
        });
        ui.add(egui::Separator::default().spacing(6.0));
    }
    egui::ScrollArea::horizontal().id_salt("link-bar-between").show(ui, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            part(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    connect_tick(ui, view, &mut cmds);
                    overlay_button(ui, view, &mut cmds);
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    heading(ui, "Offset");
                    nudge_button(ui, -1, &mut cmds);
                    offset_field(ui, view, &mut cmds);
                    nudge_button(ui, 1, &mut cmds);
                });
                ui.horizontal(|ui| {
                    at_cursor_button(ui, &mut cmds);
                    sync_offset_button(ui, view, &mut cmds);
                });
            });
            part(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    find_tick(ui, view, &mut cmds);
                    search_options(ui, view, &mut cmds);
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.0;
                    search_buttons(ui, view, &mut cmds);
                });
            });
            part(ui, |ui| {
                heading(ui, "Tolerance");
                tolerance_control(ui, view, &mut cmds, 56.0);
            });
            part(ui, |ui| {
                heading(ui, "Result");
                let (text, at, n) = result_text(view, false);
                let ink = if n > 0 { p.ink } else { p.muted };
                ui.label(RichText::new(text).color(ink))
                    .on_hover_text("Result: the place in use among those the search found, and how well it agrees");
                result_buttons(ui, None, at, n, &mut cmds);
            });
            part(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    copy_tick(ui, view, &mut cmds);
                    copy_options(ui, view, &mut cmds);
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.0;
                    copy_buttons(ui, view, &mut cmds);
                });
            });
            part(ui, |ui| {
                heading(ui, "Differences");
                difference_rows(ui, view, &mut cmds, false);
            });
            part(ui, |ui| {
                heading(ui, "Maps");
                maps_buttons(ui, false, &mut cmds);
            });
            if let Some(note) = &view.note {
                ui.vertical(|ui| {
                    ui.set_max_width(320.0);
                    ui.add(egui::Label::new(RichText::new(note).color(p.muted)).wrap());
                });
            }
        });
    });
    cmds
}

/// What a copy's tip says happens afterwards.
const CELLS: &str = "One undo step there.";
const MAP_TEXT: &str = "Where the other file has no map at that place, it gets a copy of the definition. One undo step there.";
const MAP_BOX: &str = "Opens the Transfer values box. Hold Shift to skip it and use the last settings. One undo step there.";
const NOTES: &str = "They are moved by the offset; a note already there is not added again.";

/// How cells are carried over.
fn copy_options(ui: &mut egui::Ui, view: &View, cmds: &mut Vec<Cmd>) {
    let width = if view.place == Place::SideBySide { ui.available_width() } else { 52.0 };
    let transfer = egui::ComboBox::from_id_salt("link-transfer").width(width).selected_text(view.transfer.short()).show_ui(ui, |ui| {
        for how in Transfer::ALL {
            if ui.selectable_label(view.transfer == how, how.label()).clicked() {
                cmds.push(Cmd::Transfer(how));
            }
        }
    });
    transfer.response.on_hover_text("Values as: map differences and percentages use each project’s Original. Repeating a map copy gives the same result. Raw selections and byte differences use the saved source and current target bytes.");
}

/// Centre a pair or a three-button row without shrinking its click targets.
fn column_row(ui: &mut egui::Ui, slots: usize, body: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        let gap = if slots == 2 { 6.0 } else { 1.0 };
        let width = slots as f32 * crate::kit::mini_width() + (slots - 1) as f32 * gap;
        ui.spacing_mut().item_spacing.x = gap;
        ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
        body(ui);
    });
}

fn row(ui: &mut egui::Ui, column: bool, slots: usize, body: impl FnOnce(&mut egui::Ui)) {
    if column {
        column_row(ui, slots, body);
    } else {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            body(ui);
        });
    }
}

impl View {
    fn destinations(&self) -> [usize; 2] {
        let me = self.side.min(1);
        if self.place == Place::Window { [me, 1 - me] } else { [0, 1] }
    }

    fn side_name(&self, side: usize) -> &'static str {
        match self.place {
            Place::Window if side == self.side.min(1) => "this file",
            Place::Window => "the other file",
            _ => ["A", "B"][side],
        }
    }

    fn can_write(&self, side: usize) -> bool {
        if side == self.side.min(1) { self.writable } else { self.other_writable }
    }
}

fn direction(place: Place, index: usize) -> crate::kit::Way {
    use crate::kit::Way;
    match (place, index) {
        (Place::Stacked, 0) => Way::Up,
        (Place::Stacked, _) => Way::Down,
        (_, 0) => Way::Left,
        _ => Way::Right,
    }
}

fn search_buttons(ui: &mut egui::Ui, view: &View, cmds: &mut Vec<Cmd>) {
    use crate::chrome::icon;
    use crate::kit::{Light, Pict, arrow_light, pict};
    for (what, mark, short) in [
        (What::Cursor, Pict::Glyph(icon::FIND), "the cursor"),
        (What::Selection, Pict::Selection, "the selection"),
        (What::Map, Pict::Glyph(icon::TABLE), "the map"),
        (What::MapName, Pict::Badge("abc"), "the map name"),
    ] {
        arrows(ui, view.place, |ui| {
            for (i, into) in view.destinations().into_iter().enumerate() {
                if i == 1 {
                    pict(ui, mark, &format!("Search for {}", what.label()));
                }
                let from = 1 - into;
                let lacks = match what {
                    What::Cursor => None,
                    What::Selection => view.lacks[from].selection.then_some("select cells in"),
                    What::Map | What::MapName => view.lacks[from].map.then_some("put the cursor in a map of"),
                };
                let found = view.found[what.index()][into];
                let places = format!("{} place{} found", found.places, if found.places == 1 { "" } else { "s" });
                let state = match found.light {
                    Light::Off => String::new(),
                    Light::Found => places,
                    Light::Aligned => format!("{places}, one in use"),
                };
                let mut tip = format!("Find {} of {} in {}", what.label(), view.side_name(from), view.side_name(into));
                if let Some(why) = lacks {
                    tip = format!("Not now: {why} {} first", view.side_name(from));
                } else if !state.is_empty() {
                    tip = format!("{tip} · {state}");
                }
                let name = format!("Find {short} in {}", ["A", "B"][into]);
                if arrow_light(ui, direction(view.place, i), &name, lacks.is_none(), found.light, &state).on_hover_text(tip).clicked() {
                    cmds.push(Cmd::Search(what, into));
                }
            }
        });
    }
}

fn copy_buttons(ui: &mut egui::Ui, view: &View, cmds: &mut Vec<Cmd>) {
    use crate::chrome::icon;
    use crate::kit::{Pict, arrow_button, pict};
    for (what, mark, short, long, after) in [
        (CopyWhat::Selection, Pict::Selection, "selection", "the selected raw bytes", CELLS),
        (CopyWhat::Map, Pict::Glyph(icon::TABLE), "map", "the map under the cursor", MAP_BOX),
        (CopyWhat::Difference, Pict::Glyph(icon::DIFF), "difference", "the raw byte difference under the cursor", CELLS),
        (
            CopyWhat::MapInfo,
            Pict::Glyph(icon::INFO),
            "map text",
            "the name, description, units and scaling of the map under the cursor (map text and structure)",
            MAP_TEXT,
        ),
        (
            CopyWhat::Notes,
            Pict::Glyph(icon::NOTE),
            "notes",
            "the notes on the selection, else on the map under the cursor, else all of them",
            NOTES,
        ),
    ] {
        arrows(ui, view.place, |ui| {
            for (i, into) in view.destinations().into_iter().enumerate() {
                if i == 1 {
                    pict(ui, mark, &format!("Copy {long}"));
                }
                let from = 1 - into;
                let lacks = match what {
                    CopyWhat::Selection => view.lacks[from].selection.then_some("select cells in"),
                    CopyWhat::Map | CopyWhat::MapInfo => view.lacks[from].map.then_some("put the cursor in a map of"),
                    _ => None,
                };
                let enabled = view.can_write(into) && lacks.is_none();
                let tip = if !view.can_write(into) {
                    format!("{} is read-only", view.side_name(into))
                } else if let Some(why) = lacks {
                    format!("Not now: {why} {} first", view.side_name(from))
                } else {
                    format!("Copy {long} of {} into {}. {after}", view.side_name(from), view.side_name(into))
                };
                let name = format!("Copy {short} to {}", ["A", "B"][into]);
                let click = arrow_button(ui, direction(view.place, i), &name, enabled).on_hover_text(tip);
                if click.clicked() {
                    let shift = ui.input(|i| i.modifiers.shift);
                    if what == CopyWhat::Map {
                        // Capture the same map on Shift-click, then skip the dialog.
                        cmds.push(Cmd::TransferValues(into));
                        if shift {
                            cmds.push(Cmd::TransferApply(into, view.settings.clone()));
                        }
                    } else {
                        cmds.push(Cmd::Copy(what, into));
                    }
                }
            }
        });
    }
}

fn search_options(ui: &mut egui::Ui, view: &View, cmds: &mut Vec<Cmd>) {
    use crate::chrome::icon;
    use crate::kit::mini;
    if mini(ui, icon::LIST, "Only inside maps", view.inside_maps, true)
        .on_hover_text("Only inside maps: places outside the searched file's maps do not count")
        .clicked()
    {
        cmds.push(Cmd::InsideMaps);
    }
}

fn tolerance_control(ui: &mut egui::Ui, view: &View, cmds: &mut Vec<Cmd>, width: f32) {
    let tolerance =
        egui::ComboBox::from_id_salt("link-tolerance").width(width).selected_text(format!("±{} %", view.tolerance)).show_ui(ui, |ui| {
            for percent in [0u8, 1, 2, 5, 10, 20] {
                if ui.selectable_label(view.tolerance == percent, format!("±{percent} %")).clicked() {
                    cmds.push(Cmd::Tolerance(percent));
                }
            }
        });
    tolerance.response.on_hover_text(
        "Tolerance: how far a cell may differ and still count as found. With 0 %, a map is found where four cells in five are unchanged.",
    );
}

/// Keep the search and copy arrows together even when the window bar wraps.
fn arrows(ui: &mut egui::Ui, place: Place, body: impl FnOnce(&mut egui::Ui)) {
    if place == Place::Stacked {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            body(ui);
        });
    } else if place == Place::SideBySide {
        column_row(ui, 3, body);
    } else {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            body(ui);
        });
        ui.add_space(2.0);
    }
}

fn sync_offset_button(ui: &mut egui::Ui, view: &View, cmds: &mut Vec<Cmd>) {
    let Some(offset) = view.sync_offset else { return };
    let sign = if offset < 0 {
        "-"
    } else if offset > 0 {
        "+"
    } else {
        ""
    };
    let label = format!("Use sync offset ({sign}0x{:X})", offset.unsigned_abs());
    let button = egui::Button::new(RichText::new(label).small());
    let button = if view.place == Place::SideBySide { button.wrap() } else { button };
    if ui
        .add(button)
        .on_hover_text("Set Compare to the difference between the two Workspace offsets. This leaves Sync scrolling and Connect unchanged.")
        .clicked()
    {
        cmds.push(Cmd::Offset(offset));
    }
}

fn offset_field(ui: &mut egui::Ui, view: &mut View, cmds: &mut Vec<Cmd>) {
    let width = match view.place {
        Place::Stacked => 54.0,
        Place::SideBySide => ui.available_width(),
        Place::Window => 64.0,
    };
    let edit = ui
        .add(
            egui::TextEdit::singleline(&mut view.offset_text)
                .desired_width(width)
                .font(egui::TextStyle::Monospace)
                .margin(egui::Margin::symmetric(4, 4)),
        )
        .on_hover_text("Offset: where the other file's bytes are, relative to this one's (hex)");
    edit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Offset of the other file"));
    if edit.lost_focus() {
        match parse_offset(&view.offset_text) {
            Some(o) if o != view.offset => cmds.push(Cmd::Offset(o)),
            _ => view.offset_text = fmt_offset(view.offset),
        }
    }
}

/// The bar of a comparison between two open projects, as WinOLS's connect bar
/// is laid out: Connect, Offset, Find, Tolerance, Result, Copy, Differences.
/// It is shown above a linked window's hex view, and between the two files in
/// the compare window (a row when they are stacked, a column when side by side).
///
/// Every search and copy has two arrows, one towards each file: the arrow
/// points at the file that is searched or written.
pub fn bar(ui: &mut egui::Ui, view: &mut View) -> Vec<Cmd> {
    use crate::chrome::icon;
    use crate::kit::mini;
    if view.place == Place::Stacked {
        return bar_between(ui, view);
    }
    let p = crate::theme::pal();
    let column = view.place == Place::SideBySide;
    let place = view.place;
    let mut cmds = Vec::new();
    let mut body = |ui: &mut egui::Ui| {
        if place == Place::Window {
            titled(ui, column, &mut cmds, "Compared with", |ui, cmds| {
                ui.label(RichText::new(&view.other).font(crate::chrome::semibold(13.5)).color(p.ink)).on_hover_text("The other project is open in its own window. Cells are coloured higher or lower than it; its curve is drawn in the 2D view.");
                if mini(ui, icon::NEW_WINDOW, "Show", false, true)
                    .on_hover_text("Show: bring the other project's window to the front")
                    .clicked()
                {
                    cmds.push(Cmd::ShowOther);
                }
                if mini(ui, icon::TABLE, "Compare window", false, true).on_hover_text("Compare window: both files in one window, stacked or side by side. Edits there go to each project's own window, as one undo step there.").clicked() {
                    cmds.push(Cmd::CompareWindow);
                }
            });
        }
        group(
            ui,
            column,
            &mut cmds,
            |ui, cmds| connect_tick(ui, view, cmds),
            |ui, cmds| {
                row(ui, column, 1, |ui| overlay_button(ui, view, cmds));
            },
        );
        titled(ui, column, &mut cmds, "Offset", |ui, cmds| {
            if column {
                offset_field(ui, view, cmds);
                column_row(ui, 3, |ui| {
                    nudge_button(ui, -1, cmds);
                    if mini(ui, icon::GOTO, "At cursor", false, true)
                        .on_hover_text("At cursor: set the offset so the two cursors line up")
                        .clicked()
                    {
                        cmds.push(Cmd::AtCursor);
                    }
                    nudge_button(ui, 1, cmds);
                });
            } else {
                nudge_button(ui, -1, cmds);
                offset_field(ui, view, cmds);
                nudge_button(ui, 1, cmds);
                at_cursor_button(ui, cmds);
            }
            sync_offset_button(ui, view, cmds);
        });
        group(
            ui,
            column,
            &mut cmds,
            |ui, cmds| find_tick(ui, view, cmds),
            |ui, cmds| {
                search_buttons(ui, view, cmds);
                row(ui, column, 1, |ui| search_options(ui, view, cmds));
            },
        );
        titled(ui, column, &mut cmds, "Tolerance", |ui, cmds| {
            let width = if column { ui.available_width() } else { 56.0 };
            tolerance_control(ui, view, cmds, width);
        });
        titled(ui, column, &mut cmds, "Result", |ui, cmds| {
            let (text, at, n) = result_text(view, column);
            let label = RichText::new(&text).color(if n > 0 { p.ink } else { p.muted });
            if column {
                ui.add(egui::Label::new(label.small()).truncate()).on_hover_text(&text);
                row(ui, true, 2, |ui| result_buttons(ui, None, at, n, cmds));
            } else {
                result_buttons(ui, Some(label), at, n, cmds);
            }
        });
        group(
            ui,
            column,
            &mut cmds,
            |ui, cmds| copy_tick(ui, view, cmds),
            |ui, cmds| {
                copy_buttons(ui, view, cmds);
                copy_options(ui, view, cmds);
            },
        );
        titled(ui, column, &mut cmds, "Differences", |ui, cmds| {
            let count = match view.differences {
                0 => "none".to_string(),
                n => n.to_string(),
            };
            let count = RichText::new(count).color(if view.differences > 0 { p.ink } else { p.muted });
            ui.label(if column { count.small() } else { count.font(crate::chrome::semibold(13.0)) })
                .on_hover_text("Runs of bytes that differ between the two files at this offset");
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                difference_rows(ui, view, cmds, column);
            });
        });
        titled(ui, column, &mut cmds, "Maps", |ui, cmds| maps_buttons(ui, column, cmds));
        if !column && let Some(note) = &view.note {
            ui.add(egui::Label::new(RichText::new(note).color(p.muted)).wrap());
        }
    };
    if column {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            body(ui);
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
            body(ui);
        });
    }
    cmds
}
