//! The 2D and 3D views of a map (SPEC3 MAP-3).
//!
//! - **2D:** every row (or column) as a line over its axis values, the cursor's
//!   one drawn bold with its original behind it, the others faint so outliers
//!   stand out. Click a point to put the cursor there; drag a point up or down
//!   to change its value (one undo step per drag).
//! - **3D:** the map as a surface coloured low to high, turned by dragging,
//!   zoomed by the wheel and drawn flatter or taller (`views/camera.rs`),
//!   with a comparison grid, optional physical spacing and a separate
//!   point-editing mode. Release applies one reviewed drag as one undo step.
//!   Very large maps are drawn from every second (third, …) cell.
//!
//! - **2D overlay:** only the chosen rows or columns, each in its own colour,
//!   on axes scaled to them alone, with an optional reference line dashed
//!   over them (MAP-3).
//!
//! Both read the cursor and selection of the map window, so the keys and the
//! entry line work the same in every view.
//!
//! The two-sided map window of a comparison uses
//! [`curve_with`] and [`surface_with`]: the other side's values are drawn in
//! place of the original, and the points or quads take the higher/lower colours.

use eframe::egui::{Align2, Color32, FontId, Mesh, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use le_core::Image;
mod camera;
mod shape;
pub(crate) use camera::{Camera, Cameras};
use le_core::maps::{Along, AxisDir, Edges, MapDef};

use crate::maps_ui::{analysis::Trace, heat};

/// Radius of a selected point of the cursor's line in the 2D view; the others are smaller.
const SELECTED_POINT: f32 = 5.0;

/// The most selected points marked besides the cursor's. More would hide the
/// graph under them, and cost time on every frame.
const MAX_DOTS: usize = 1000;

/// A dot that shows on every colour a surface can have: the accent colour in a
/// ring of the ink that reads on it, so one of the two stands out.
fn surface_dot(painter: &eframe::egui::Painter, at: Pos2, radius: f32) {
    let p = crate::theme::pal();
    painter.circle(at, radius, p.accent, Stroke::new(1.5, p.on_accent));
}

/// What the 2D view asked for.
#[derive(Debug, PartialEq)]
pub enum Action {
    None,
    /// Put the cursor on this cell (Shift: extend the selection).
    Pick {
        cell: (usize, usize),
        extend: bool,
    },
    /// Set this cell to this value; `start` on the first frame of a drag.
    Drag {
        cell: (usize, usize),
        value: f64,
        start: bool,
    },
}

/// The cell at position `i` of line `line`.
fn cell(along: Along, line: usize, i: usize) -> (usize, usize) {
    match along {
        Along::Rows => (line, i),
        Along::Columns => (i, line),
    }
}

/// The other side of a comparison, drawn with a map in place of its original.
pub struct Overlay<'a> {
    /// The other side's value of each cell, row after row (`row * columns + col`).
    pub values: Vec<Option<f64>>,
    /// Physical axes already converted to the visible map's units.
    pub xs: Vec<f64>,
    pub ys: Vec<f64>,
    /// The colour its line or grid is drawn in.
    pub colour: Color32,
    /// What it is, for the 3D view's note, e.g. "lines: side B".
    pub label: &'a str,
    /// A fill per cell (row after row), such as the higher/lower colours;
    /// transparent leaves the usual fill.
    pub fills: &'a [Color32],
}

impl Overlay<'_> {
    fn at(&self, r: usize, c: usize) -> Option<f64> {
        if r >= self.ys.len() || c >= self.xs.len() {
            return None;
        }
        self.values.get(r * self.xs.len() + c).copied().flatten().filter(|x| x.is_finite())
    }

    fn fill(&self, map: &MapDef, r: usize, c: usize) -> Option<Color32> {
        self.fills.get(r * map.columns as usize + c).copied().filter(|f| *f != Color32::TRANSPARENT)
    }
}

/// Smallest and largest current or original value in the map (or the
/// overlay's values in place of the original).
fn range(map: &MapDef, image: &Image, overlay: Option<&Overlay>) -> (f64, f64) {
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    let mut include = |value: f64| {
        lo = lo.min(value);
        hi = hi.max(value);
    };
    for r in 0..map.rows as usize {
        for c in 0..map.columns as usize {
            if let Some(v) = map.value_at(image, r, c) {
                include(v);
            }
            if overlay.is_none()
                && let Some(v) = map.original_at(image, r, c)
            {
                include(v);
            }
        }
    }
    if let Some(o) = overlay {
        for &v in o.values.iter().flatten().filter(|v| v.is_finite()) {
            include(v);
        }
    }
    if lo > hi {
        (0.0, 1.0)
    } else if lo == hi {
        (lo - 1.0, hi + 1.0)
    } else {
        (lo, hi)
    }
}

/// A missing measurement or an invalid conversion breaks the polyline.
fn segments(points: impl IntoIterator<Item = Option<Pos2>>) -> Vec<Vec<Pos2>> {
    let mut line = Vec::new();
    let mut runs = Vec::new();
    for point in points {
        match point {
            Some(p) if p.is_finite() => line.push(p),
            _ if !line.is_empty() => runs.push(std::mem::take(&mut line)),
            _ => {}
        }
    }
    if !line.is_empty() {
        runs.push(line);
    }
    runs
}

fn draw_lines(painter: &eframe::egui::Painter, runs: Vec<Vec<Pos2>>, stroke: Stroke, dashed: bool) {
    for run in runs {
        if run.len() == 1 {
            painter.circle_filled(run[0], 1.8, stroke.color);
        } else if dashed {
            painter.add(Shape::dashed_line(&run, stroke, 5., 4.));
        } else {
            painter.add(Shape::line(run, stroke));
        }
    }
}

fn other_axis(map: &MapDef, image: &Image, overlay: Option<&Overlay>, dir: AxisDir) -> Vec<f64> {
    match overlay {
        Some(o) if dir == AxisDir::X => o.xs.clone(),
        Some(o) => o.ys.clone(),
        None => map.axis_values_in(dir, image.baseline()),
    }
}

fn tick_fits(x: f32, previous: f32) -> bool {
    (x - previous).abs() > 36.
}

#[test]
fn descending_ticks_keep_the_same_clearance_as_ascending_ticks() {
    for axis in [[0., 50., 100.], [100., 50., 0.]] {
        let mut last = f32::MIN;
        for x in axis {
            assert!(tick_fits(x, last));
            last = x;
        }
        assert!(!tick_fits(last + 5., last));
    }
}

fn fmt(v: f64) -> String {
    if v.abs() >= 1000.0 || v.fract() == 0.0 {
        format!("{v:.0}")
    } else if v.abs() >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.3}")
    }
}

/// The 2D view. `dragging` holds the cell being dragged between frames.
#[cfg(test)]
pub fn curve(
    ui: &mut Ui,
    map: &MapDef,
    image: &Image,
    along: Along,
    cursor: (usize, usize),
    selected: &dyn Fn(usize, usize) -> bool,
    dragging: &mut Option<(usize, usize)>,
) -> Action {
    curve_with(ui, map, image, along, cursor, selected, dragging, None)
}

/// The 2D view, with the other side of a comparison drawn in place of the
/// original when `overlay` is given.
#[allow(clippy::too_many_arguments)]
pub fn curve_with(
    ui: &mut Ui,
    map: &MapDef,
    image: &Image,
    along: Along,
    cursor: (usize, usize),
    selected: &dyn Fn(usize, usize) -> bool,
    dragging: &mut Option<(usize, usize)>,
    overlay: Option<&Overlay>,
) -> Action {
    plot_curve(ui, map, image, along, cursor, selected, dragging, overlay, None)
}

/// Fractional indices from a physical axis lookup must follow the same
/// non-uniform or descending horizontal scale as the plotted values.
fn coordinate(positions: &[f64], index: f64) -> Option<f64> {
    if !(0.0..=positions.len().checked_sub(1)? as f64).contains(&index) {
        return None;
    }
    let lo = positions[index.floor() as usize];
    let hi = positions[index.ceil() as usize];
    Some(lo + (hi - lo) * index.fract())
}

#[test]
fn analyser_marker_tracks_fractional_positions_on_uneven_axes() {
    let axis = [2000., 1350., 800.];
    assert_eq!(coordinate(&axis, 1.5), Some(1075.));
    assert_eq!(coordinate(&axis, 2.), Some(800.));
    assert_eq!(coordinate(&axis, -0.5), None);
    assert_eq!(coordinate(&axis, 2.1), None);
}

#[allow(clippy::too_many_arguments)]
pub fn plot_curve(
    ui: &mut Ui,
    map: &MapDef,
    image: &Image,
    along: Along,
    cursor: (usize, usize),
    selected: &dyn Fn(usize, usize) -> bool,
    dragging: &mut Option<(usize, usize)>,
    overlay: Option<&Overlay>,
    trace: Option<&Trace>,
) -> Action {
    let (lines, points) = match along {
        Along::Rows => (map.rows as usize, map.columns as usize),
        Along::Columns => (map.columns as usize, map.rows as usize),
    };
    let cur_line = if along == Along::Rows { cursor.0 } else { cursor.1 };
    let (dir, cross) = if along == Along::Rows { (AxisDir::X, AxisDir::Y) } else { (AxisDir::Y, AxisDir::X) };
    let mut pos = map.axis_values(dir, image);
    let mut other_pos = other_axis(map, image, overlay, dir);
    if !Spacing::ordered(&pos) || !Spacing::ordered(&other_pos) {
        if pos.len() > 1 || other_pos.len() > 1 {
            ui.colored_label(ui.visuals().warn_fg_color, "Unordered or missing breakpoints · both lines use index spacing");
        }
        pos = (0..pos.len()).map(|i| i as f64).collect();
        other_pos = (0..other_pos.len()).map(|i| i as f64).collect();
    }
    let lines_axis = map.axis_values(cross, image);
    let other_lines = other_axis(map, image, overlay, cross);
    let other_line = other_lines
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - lines_axis[cur_line]).abs().total_cmp(&(*b - lines_axis[cur_line]).abs()))
        .map(|(i, _)| i)
        .unwrap_or(0);
    if other_lines.get(other_line) != lines_axis.get(cur_line)
        && let Some(&other) = other_lines.get(other_line)
    {
        ui.weak(format!("{} = {} · nearest reference slice at {}", cross.label(), lines_axis[cur_line], other));
    }
    let (pmin, pmax) = pos.iter().chain(&other_pos).fold((f64::MAX, f64::MIN), |(a, b), &p| (a.min(p), b.max(p)));
    let (lo, hi) = range(map, image, overlay);
    let (lo, hi) = trace.map_or((lo, hi), |t| t.bounds((lo, hi)));
    let pad = (hi - lo) * 0.06;
    let (lo, hi) = (lo - pad, hi + pad);

    let size = Vec2::new(ui.available_width(), ui.available_height().max(160.0));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let v = ui.visuals().clone();
    painter.rect_filled(rect, 2.0, v.extreme_bg_color);
    let plot = Rect::from_min_max(Pos2::new(rect.left() + 58.0, rect.top() + 10.0), Pos2::new(rect.right() - 12.0, rect.bottom() - 22.0));
    let x_of = |p: f64| if pmax > pmin { plot.left() + ((p - pmin) / (pmax - pmin)) as f32 * plot.width() } else { plot.center().x };
    let y_of = |val: f64| plot.bottom() - ((val - lo) / (hi - lo)) as f32 * plot.height();
    let val_of = |y: f32| lo + (plot.bottom() - y) as f64 / plot.height() as f64 * (hi - lo);
    let font = FontId::monospace(10.0);

    // Grid and labels.
    let grid_col = v.widgets.noninteractive.bg_stroke.color;
    for k in 0..=4 {
        let val = lo + (hi - lo) * k as f64 / 4.0;
        let y = y_of(val);
        painter.hline(plot.x_range(), y, Stroke::new(0.5, grid_col));
        painter.text(Pos2::new(plot.left() - 4.0, y), Align2::RIGHT_CENTER, fmt(val), font.clone(), v.weak_text_color());
    }
    let mut last_label = f32::MIN;
    for &p in &pos {
        let x = x_of(p);
        painter.vline(x, plot.y_range(), Stroke::new(0.5, grid_col));
        if tick_fits(x, last_label) {
            painter.text(Pos2::new(x, plot.bottom() + 3.0), Align2::CENTER_TOP, fmt(p), font.clone(), v.weak_text_color());
            last_label = x;
        }
    }

    let point = |line: usize, i: usize| -> Option<Pos2> {
        let (r, c) = cell(along, line, i);
        map.value_at(image, r, c).map(|val| Pos2::new(x_of(pos[i]), y_of(val)))
    };
    // The other lines, faint, so one that stands out can be seen.
    let mark = crate::theme::pal().accent;
    if lines <= 256 {
        let faint = v.text_color().gamma_multiply(0.18);
        for line in (0..lines).filter(|&l| l != cur_line) {
            draw_lines(&painter, segments((0..points).map(|i| point(line, i))), Stroke::new(1., faint), false);
        }
        // The rest of a selection that takes in more than the cursor's line.
        let chosen = |&(line, i): &(usize, usize)| {
            let (r, c) = cell(along, line, i);
            line != cur_line && selected(r, c)
        };
        let chosen: Vec<_> = (0..lines).flat_map(|line| (0..points).map(move |i| (line, i))).filter(chosen).take(MAX_DOTS + 1).collect();
        if chosen.len() <= MAX_DOTS {
            for p in chosen.into_iter().filter_map(|(line, i)| point(line, i)) {
                painter.circle_filled(p, 3.0, mark);
            }
        }
    }
    // The cursor's line: its original (or the other side) behind it where it differs.
    let original = segments(other_pos.iter().enumerate().map(|(i, &x)| {
        let (r, c) = cell(along, other_line, i);
        let value = match overlay {
            Some(o) => o.at(r, c),
            None => map.original_at(image, r, c),
        }?;
        Some(Pos2::new(x_of(x), y_of(value)))
    }));
    let current = segments((0..points).map(|i| point(cur_line, i)));
    if overlay.is_some() || original != current {
        let stroke = overlay.map_or_else(|| Stroke::new(1.2, v.weak_text_color()), |o| Stroke::new(1.6, o.colour));
        draw_lines(&painter, original, stroke, overlay.is_none());
    }
    draw_lines(&painter, current, Stroke::new(2., v.text_color()), false);
    for i in 0..points {
        if point(cur_line, i).is_none() {
            let pt = Pos2::new(x_of(pos[i]), plot.center().y);
            painter.text(pt, Align2::CENTER_CENTER, "×", font.clone(), v.warn_fg_color);
            if response.hover_pos().is_some_and(|x| x.distance(pt) < 10.) {
                response.clone().on_hover_text("Missing or non-finite cell · editing disabled here");
            }
        }
    }
    for i in 0..points {
        let Some(p) = point(cur_line, i) else { continue };
        let c = cell(along, cur_line, i);
        let shaded = overlay.and_then(|o| o.fill(map, c.0, c.1));
        let (radius, fill) = if selected(c.0, c.1) { (SELECTED_POINT, mark) } else { (3.5, shaded.unwrap_or(v.extreme_bg_color)) };
        painter.circle(p, radius, fill, Stroke::new(1.2, v.text_color()));
        if c == cursor {
            painter.circle_stroke(p, 8.0, Stroke::new(2.0, mark));
        }
    }

    if let Some(trace) = trace {
        let cells = (0..lines).filter(|&line| lines <= 256 || line == cur_line).flat_map(|line| {
            let point = &point;
            (0..points).filter_map(move |i| {
                let (r, c) = cell(along, line, i);
                Some((r * map.columns as usize + c, point(line, i)?))
            })
        });
        trace.plot(
            &painter,
            |p| {
                let axis = coordinate(&pos, if along == Along::Rows { p.col } else { p.row })?;
                Some(Pos2::new(x_of(axis), y_of(p.value)))
            },
            cells,
        );
    }

    // Which point is under the pointer: the cursor's line first, then any line.
    let nearest = |at: Pos2| -> Option<(usize, usize)> {
        let consider = |line: usize, best: &mut Option<((usize, usize), f32)>| {
            for i in 0..points {
                if let Some(p) = point(line, i) {
                    let d = p.distance(at);
                    if d < 10.0 && best.is_none_or(|b| d < b.1) {
                        *best = Some((cell(along, line, i), d));
                    }
                }
            }
        };
        let mut best = None;
        consider(cur_line, &mut best);
        if best.is_none() && lines <= 256 {
            for line in 0..lines {
                consider(line, &mut best);
            }
        }
        best.map(|b| b.0)
    };
    if let Some(at) = response.hover_pos()
        && let Some((r, c)) = nearest(at)
        && let Some(val) = map.value_at(image, r, c)
    {
        let i = if along == Along::Rows { c } else { r };
        painter.text(
            Pos2::new(plot.right(), plot.top()),
            Align2::RIGHT_TOP,
            format!("row {} column {}  ·  at {}  ·  {} {}", r + 1, c + 1, fmt(pos[i]), fmt(val), map.unit),
            font,
            v.text_color(),
        );
    }
    let shift = ui.input(|i| i.modifiers.shift);
    if response.drag_started() {
        // Where the button went down, not where the pointer is once it counts as a drag.
        *dragging = ui.input(|i| i.pointer.press_origin()).or(response.interact_pointer_pos()).and_then(nearest);
        if let Some(c) = *dragging {
            return Action::Drag { cell: c, value: map.value_at(image, c.0, c.1).unwrap_or(0.0), start: true };
        }
    }
    if let (Some(c), Some(at)) = (*dragging, response.interact_pointer_pos())
        && response.dragged()
    {
        return Action::Drag { cell: c, value: val_of(at.y.clamp(plot.top(), plot.bottom())), start: false };
    }
    if !response.is_pointer_button_down_on() {
        *dragging = None;
    }
    if response.clicked()
        && let Some(c) = response.interact_pointer_pos().and_then(nearest)
    {
        return Action::Pick { cell: c, extend: shift };
    }
    Action::None
}

/// The 3D view, with the other side of a comparison drawn over it as lines
/// (in place of the original) and its fills on the quads, when given.
#[allow(clippy::too_many_arguments)]
pub fn surface_with(
    ui: &mut Ui,
    map: &MapDef,
    image: &Image,
    yaw: &mut f32,
    pitch: &mut f32,
    cursor: (usize, usize),
    overlay: Option<&Overlay>,
    physical: bool,
) -> bool {
    // The caller keeps a turn and a tilt only, so the wheel is left alone here.
    let mut camera = Camera::turned(*yaw, *pitch);
    let mut state = Surface { physical, fixed: true, ..Default::default() };
    let action = surface(ui, map, image, &mut camera, cursor, overlay, None, &mut state);
    (*yaw, *pitch) = (camera.yaw, camera.pitch);
    !matches!(action, SurfaceAction::None)
}

/// The 3D view to look at only, as "Preview selection" shows it. The caller
/// keeps the camera, and draws its controls with [`Camera::controls`].
pub fn surface_look(ui: &mut Ui, map: &MapDef, image: &Image, camera: &mut Camera, cursor: (usize, usize)) {
    surface(ui, map, image, camera, cursor, None, None, &mut Surface::default());
}

#[derive(Default)]
pub(super) struct Surface {
    pub(super) physical: bool,
    /// The view is at the fitted size and the usual height, whatever the wheel does.
    fixed: bool,
    edit: bool,
    drag: Option<PointDrag>,
    shape: Option<shape::Draft>,
    /// The selected block, when it is more than the cursor's cell.
    selection: Option<Edges>,
    #[cfg(test)]
    pub(super) cursor_point: Option<Pos2>,
}

struct PointDrag {
    cell: (usize, usize),
    start: Pos2,
    value: f64,
    per_pixel: f64,
    document: crate::app::document::DocumentStamp,
    definition: MapDef,
    generation: u64,
}

impl Surface {
    pub(super) fn cancel(&mut self) {
        self.drag = None;
        self.shape = None;
    }
}

enum SurfaceAction {
    None,
    Turn,
    Pick((usize, usize), bool),
    Start((usize, usize), Pos2, f64, f64),
    Release(Result<le_core::edit::Proposal, String>),
}

pub(super) fn edit_surface(
    ui: &mut Ui,
    map: &MapDef,
    win: &mut super::MapWindow,
    grid: &mut crate::grid::HexGrid,
    project: Option<&le_core::project::Project>,
) -> bool {
    let area = win.corners();
    let enabled = win.writable && map.check_writable().is_ok() && project.is_none_or(|p| p.is_writable());
    let s = &mut win.surface;
    s.selection = (area.from != area.to).then(|| area.edges());
    if !enabled {
        s.edit = false;
    }
    if s.drag.as_ref().is_some_and(|d| {
        !s.edit || d.cell != win.cursor || d.definition != *map || d.generation != win.edit_generation || !d.document.matches(grid, None)
    }) {
        s.cancel();
        win.note = Some("Drag cancelled because the edit target changed.".into());
    }
    if s.shape.as_ref().is_some_and(|d| !enabled || !d.current(map, area, win.edit_generation, grid, project)) {
        s.cancel();
        win.note = Some("Shape preview cancelled because the selection or map changed.".into());
    }
    let mut took = false;
    // The height and "Reset view" change how the map is looked at only: a drag or a shape preview goes on.
    let mut looked = false;
    let mut start_shape = false;
    ui.horizontal_wrapped(|ui| {
        took |= ui.selectable_value(&mut s.physical, false, "Index").clicked();
        took |= ui.selectable_value(&mut s.physical, true, "Physical").on_hover_text("Space each axis by its actual breakpoints").clicked();
        if win.writable {
            ui.separator();
            took |= ui.selectable_value(&mut s.edit, false, "Rotate").clicked();
            took |= ui.add_enabled_ui(enabled, |ui| ui.selectable_value(&mut s.edit, true, "Edit point")).inner.clicked();
            start_shape = ui
                .add_enabled(enabled && area.from != area.to && s.shape.is_none(), eframe::egui::Button::new("Shape selection"))
                .on_disabled_hover_text("Select an area in the table or Shift-click another surface point first.")
                .clicked();
        }
        ui.separator();
        looked = win.camera.controls(ui, Camera::default());
    });
    if took || ui.input(|i| i.key_pressed(eframe::egui::Key::Escape)) {
        s.cancel();
    } else if start_shape {
        took = true;
        s.cancel();
        s.edit = false;
        s.physical = true;
        win.confirm = None;
        win.pending = None;
        win.paste_review = None;
        win.note = None;
        s.shape = Some(shape::Draft::new(map, area, win.edit_generation, grid, project));
    }
    let mut shaped = None;
    if let Some(d) = &mut s.shape {
        let (close, proposal) = d.panel(ui, grid, project, &win.pack_id);
        shaped = proposal;
        if close {
            s.cancel();
            took = true;
        }
    }
    // A bank group kept in step lists its maps first.
    if let Some(proposal) = shaped.and_then(|proposal| win.keep_in_step(grid, proposal)) {
        grid.changes.seal();
        grid.commit(proposal);
        grid.changes.seal();
    }
    let s = &mut win.surface;
    let action = surface(ui, map, &grid.image, &mut win.camera, win.cursor, None, win.analysis.visible(), s);
    match action {
        SurfaceAction::None => return took || looked,
        SurfaceAction::Turn => {}
        SurfaceAction::Pick(cell, extend) => {
            if extend {
                win.anchor.get_or_insert(win.cursor);
            } else {
                win.anchor = None;
            }
            win.cursor = cell;
        }
        SurfaceAction::Start(cell, start, value, per_pixel) if enabled => {
            win.anchor = None;
            win.cursor = cell;
            win.note = None;
            win.confirm = None;
            win.pending = None;
            win.paste_review = None;
            s.drag = Some(PointDrag {
                cell,
                start,
                value,
                per_pixel,
                document: crate::app::document::DocumentStamp::capture(grid, None),
                definition: map.clone(),
                generation: win.edit_generation,
            });
        }
        SurfaceAction::Release(result) if enabled => match result {
            Ok(p) if !p.is_empty() => {
                grid.changes.seal();
                win.commit_cells(grid, p);
            }
            Ok(_) => win.note = Some("The point is unchanged at stored precision.".into()),
            Err(e) => win.note = Some(e),
        },
        _ => {}
    }
    true
}

/// Convert a fractional table index (including a telemetry location) into
/// the same normalized coordinate used by the surface vertices and ticks.
struct Spacing<'a> {
    axis: &'a [f64],
    physical: bool,
    start: f64,
    span: f64,
}

impl<'a> Spacing<'a> {
    fn ordered(axis: &[f64]) -> bool {
        axis.len() > 1
            && axis.iter().all(|x| x.is_finite())
            && (axis[axis.len() - 1] - axis[0]).is_finite()
            && (axis.windows(2).all(|w| w[0] < w[1]) || axis.windows(2).all(|w| w[0] > w[1]))
    }

    /// Both grids occupy the same physical domain and orientation. The
    /// reference may have a different number, direction and span of points.
    fn pair(a: &'a [f64], b: &'a [f64], physical: bool) -> (Self, Self) {
        let (lo, hi) = a.iter().chain(b).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        let physical = physical && Self::ordered(a) && Self::ordered(b) && (hi - lo).is_finite();
        let (start, span) = if physical && a[0] > a[1] { (hi, lo - hi) } else { (lo, hi - lo) };
        (Self { axis: a, physical, start, span }, Self { axis: b, physical, start, span })
    }

    #[cfg(test)]
    fn new(axis: &'a [f64], physical: bool) -> Self {
        Self::pair(axis, axis, physical).0
    }

    fn position(&self, index: f64) -> f64 {
        if self.axis.len() < 2 {
            return 0.5;
        }
        let end = self.axis.len() - 1;
        let index = index.clamp(0., end as f64);
        if !self.physical {
            return index / end as f64;
        }
        let value = coordinate(self.axis, index).unwrap_or(self.start);
        (value - self.start) / self.span
    }
}

fn point_proposal(map: &MapDef, image: &Image, (r, c): (usize, usize), value: f64) -> Result<(f64, le_core::edit::Proposal), String> {
    let p = map.propose_values(image, &[(map.cell_offset(r, c), value)], "drag point in 3D")?;
    if p.clamped > 0 {
        return Err("Outside the storage range. Release to cancel.".into());
    }
    let stored = if p.is_empty() { map.value_at(image, r, c).ok_or("Missing point")? } else { map.value_of(map.try_raw_for(value)?.0) };
    Ok((stored, p))
}

#[allow(clippy::too_many_arguments)]
fn surface(
    ui: &mut Ui,
    map: &MapDef,
    image: &Image,
    camera: &mut Camera,
    cursor: (usize, usize),
    overlay: Option<&Overlay>,
    trace: Option<&Trace>,
    state: &mut Surface,
) -> SurfaceAction {
    let (rows, cols) = (map.rows as usize, map.columns as usize);
    if rows < 2 || cols < 2 {
        ui.weak("The 3D view needs at least two rows and two columns. Use the 2D view for a curve.");
        return SurfaceAction::None;
    }
    let xs = map.axis_values(le_core::maps::AxisDir::X, image);
    let ys = map.axis_values(le_core::maps::AxisDir::Y, image);
    let ref_x = other_axis(map, image, overlay, AxisDir::X);
    let ref_y = other_axis(map, image, overlay, AxisDir::Y);
    let (sx, ref_sx) = Spacing::pair(&xs, &ref_x, state.physical);
    let (sy_axis, ref_sy) = Spacing::pair(&ys, &ref_y, state.physical);
    let axes_differ = xs != ref_x || ys != ref_y;
    if axes_differ && !state.physical {
        ui.weak("Breakpoints differ · index mode aligns the ends of each grid. Choose physical spacing to compare positions.");
    }
    if state.physical && (!sx.physical || !sy_axis.physical) {
        let which = if sx.physical {
            "Y"
        } else if sy_axis.physical {
            "X"
        } else {
            "X and Y"
        };
        ui.colored_label(ui.visuals().warn_fg_color, format!("{which} using index spacing. Check breakpoint order and missing values."));
    }
    let size = Vec2::new(ui.available_width(), ui.available_height().max(100.0));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    if !state.edit && response.dragged() {
        camera.turn(response.drag_delta());
    }
    let wheeled = !state.fixed && response.hovered() && camera.wheel(ui, rect);
    let painter = ui.painter_at(rect);
    let v = ui.visuals().clone();
    painter.rect_filled(rect, 2.0, v.extreme_bg_color);
    let hint = if state.edit {
        "Drag a point vertically · Esc cancels"
    } else if state.fixed {
        "Drag to rotate"
    } else {
        "Drag to rotate · wheel to zoom"
    };
    painter.text(rect.left_top() + Vec2::new(6.0, 4.0), Align2::LEFT_TOP, hint, FontId::proportional(11.0), v.weak_text_color());

    // Large maps are drawn from every `step`th cell, always including the last.
    let step = rows.max(cols).div_ceil(96).max(1);
    let pick = |n: usize, selected: usize| -> Vec<usize> {
        if n == 0 {
            return Vec::new();
        }
        let mut v: Vec<usize> = (0..n).step_by(step.max(n.div_ceil(96))).collect();
        v.extend([n - 1, selected.min(n - 1)]);
        v.sort_unstable();
        v.dedup();
        v
    };
    let (rs, cs) = (pick(rows, cursor.0), pick(cols, cursor.1));
    let bounds = range(map, image, overlay);
    let review = state.shape.as_ref().and_then(|s| s.preview());
    let (lo, hi) = review.map_or(bounds, |p| p.bounds(bounds));
    let (lo, hi) = trace.map_or((lo, hi), |t| t.bounds((lo, hi)));
    let lens = camera.lens(rect);
    // Model: across the columns, down the rows and up the value range, each from 0 to 1.
    let project_xy = |u: f64, v: f64, val: f64| lens.point(u as f32, v as f32, ((val - lo) / (hi - lo)) as f32);
    let project_fraction = |c: f64, r: f64, val: f64| project_xy(sx.position(c), sy_axis.position(r), val);
    let project = |c: usize, r: usize, val: f64| project_fraction(c as f64, r as f64, val);
    let at = |r: usize, c: usize| review.and_then(|p| p.height(r, c)).or_else(|| map.value_at(image, r, c));

    // The axes, for reference: the floor's outline at the lowest value, a value
    // scale up the back corner, and the axis breakpoints along the two front edges.
    let axis_col = v.text_color().gamma_multiply(0.75);
    let axis_stroke = Stroke::new(1.0, v.weak_text_color().gamma_multiply(0.8));
    let floor = [(0, 0), (0, cols - 1), (rows - 1, cols - 1), (rows - 1, 0)].map(|(r, c)| project(c, r, lo));
    let back = (0..4).max_by(|&a, &b| floor[a].1.total_cmp(&floor[b].1)).unwrap_or(0);
    painter.add(Shape::closed_line(floor.iter().map(|p| p.0).collect(), axis_stroke));
    let corners = [(0usize, 0usize), (0, cols - 1), (rows - 1, cols - 1), (rows - 1, 0)];
    let (br, bc) = corners[back];
    let small = FontId::proportional(10.0);
    // Value scale: five ticks from the lowest to the highest; on a surface
    // drawn too flat for their numbers, the two ends only or none.
    let bottom = project(bc, br, lo).0;
    let top = project(bc, br, hi).0;
    let ticks = match bottom.y - top.y {
        tall if tall >= 44.0 => 4,
        tall if tall >= 12.0 => 1,
        _ => 0,
    };
    let unit = map.unit.trim();
    if ticks > 0 {
        painter.line_segment([bottom, top], axis_stroke);
        for i in 0..=ticks {
            let val = lo + (hi - lo) * i as f64 / ticks as f64;
            let p = project(bc, br, val).0;
            painter.line_segment([p, p + Vec2::new(-4.0, 0.0)], axis_stroke);
            painter.text(p + Vec2::new(-6.0, 0.0), Align2::RIGHT_CENTER, axis_number(val), small.clone(), axis_col);
        }
        if !unit.is_empty() {
            painter.text(top + Vec2::new(0.0, -6.0), Align2::CENTER_BOTTOM, unit, small.clone(), axis_col);
        }
    }
    // Breakpoints: X along the front row edge, Y along the front column edge.
    let front_row = if project(0, 0, lo).1 < project(0, rows - 1, lo).1 { 0 } else { rows - 1 };
    let front_col = if project(0, 0, lo).1 < project(cols - 1, 0, lo).1 { 0 } else { cols - 1 };
    let mid = floor[0].0.lerp(floor[2].0, 0.5);
    let away = |p: Pos2| {
        let d = p - mid;
        let n = d.length().max(1.0);
        p + d / n * 12.0
    };
    let tick_every = |n: usize| n.div_ceil(8).max(1);
    for c in (0..cols).step_by(tick_every(cols)) {
        let label = xs.get(c).copied().filter(|x| x.is_finite()).map_or_else(|| c.to_string(), axis_number);
        let p = project(c, front_row, lo).0;
        painter.text(away(p), Align2::CENTER_CENTER, label, small.clone(), axis_col);
    }
    for r in (0..rows).step_by(tick_every(rows)) {
        let label = ys.get(r).copied().filter(|y| y.is_finite()).map_or_else(|| r.to_string(), axis_number);
        let p = project(front_col, r, lo).0;
        painter.text(away(p), Align2::CENTER_CENTER, label, small.clone(), axis_col);
    }
    let name_of = |dir: le_core::maps::AxisDir, fallback: &str| {
        let a = map.axis(dir);
        let n = if a.name.trim().is_empty() { fallback.to_string() } else { a.name.trim().to_string() };
        if a.unit.trim().is_empty() { n } else { format!("{n} ({})", a.unit.trim()) }
    };
    let x_end = project(cols - 1, front_row, lo).0;
    painter.text(
        away(away(x_end)),
        Align2::CENTER_CENTER,
        name_of(le_core::maps::AxisDir::X, "X"),
        FontId::proportional(11.0),
        v.text_color(),
    );
    let y_end = project(front_col, rows - 1, lo).0;
    painter.text(
        away(away(y_end)),
        Align2::CENTER_CENTER,
        name_of(le_core::maps::AxisDir::Y, "Y"),
        FontId::proportional(11.0),
        v.text_color(),
    );

    // Quads, far ones first.
    let mut quads = Vec::with_capacity(rs.len() * cs.len());
    let mut missing = Vec::new();
    for (ri, w) in rs.windows(2).enumerate() {
        for (ci, k) in cs.windows(2).enumerate() {
            let corners = [(w[0], k[0]), (w[0], k[1]), (w[1], k[1]), (w[1], k[0])];
            // Decimation must not hide an invalid sample inside a larger face.
            if let Some((r, c)) = (w[0]..=w[1]).find_map(|r| (k[0]..=k[1]).find(|&c| at(r, c).is_none()).map(|c| (r, c))) {
                missing.push((r, c));
                continue;
            }
            let vals = corners.map(|(r, c)| at(r, c).expect("face was checked"));
            let pts = std::array::from_fn::<_, 4, _>(|i| project(corners[i].1, corners[i].0, vals[i]));
            let depth = pts.iter().map(|p| p.1).sum::<f32>() / 4.0;
            let mean = vals.iter().sum::<f64>() / 4.0;
            // A little light from the slope, so the shape reads.
            let slope = ((vals[1] - vals[0]) + (vals[2] - vals[3])) / (hi - lo);
            let fill = overlay.and_then(|o| o.fill(map, w[0], k[0]));
            quads.push((depth, ri, ci, pts.map(|p| p.0), mean, slope as f32, fill));
        }
    }
    quads.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut mesh = Mesh::default();
    let edges = quads.len() <= 48 * 48;
    let mut outline = Vec::new();
    for (_, _, _, p, mean, slope, fill) in &quads {
        let t = ((mean - lo) / (hi - lo)) as f32;
        let base = fill.map_or_else(|| heat(t, v.dark_mode).gamma_multiply(2.2), |f| f.to_opaque());
        let shade = (1.0 - slope.abs().min(1.0) * 0.35).clamp(0.6, 1.0);
        let col = Color32::from_rgba_unmultiplied(
            (base.r() as f32 * shade) as u8,
            (base.g() as f32 * shade) as u8,
            (base.b() as f32 * shade) as u8,
            255,
        );
        let i = mesh.vertices.len() as u32;
        for q in p {
            mesh.colored_vertex(*q, col);
        }
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i, i + 2, i + 3);
        if edges {
            let stroke = Stroke::new(0.5, Color32::from_black_alpha(70));
            if sharp(p) {
                // Joined round so sharp a corner, the outline would get a spike that can cross the whole view.
                outline.extend((0..4).map(|i| Shape::line_segment([p[i], p[(i + 1) % 4]], stroke)));
            } else {
                outline.push(Shape::closed_line(p.to_vec(), stroke));
            }
        }
    }
    painter.add(Shape::mesh(mesh));
    painter.extend(outline);

    missing.sort_unstable();
    missing.dedup();
    for (r, c) in missing {
        let pt = project(c, r, lo).0;
        painter.text(pt, Align2::CENTER_CENTER, "×", small.clone(), v.warn_fg_color);
        if response.hover_pos().is_some_and(|p| p.distance(pt) < 10.) {
            response.clone().on_hover_text(format!("R{} C{} · missing or non-finite value. Editing disabled here.", r + 1, c + 1));
        }
    }
    // Draw on the reference's own grid. Include every sample when checking
    // gaps so that even a decimated wire never bridges invalid values.
    let other_at = |r: usize, c: usize| match overlay {
        Some(o) => o.at(r, c),
        None => map.original_at(image, r, c),
    };
    let changed = axes_differ || rs.iter().any(|&r| cs.iter().any(|&c| at(r, c) != other_at(r, c)));
    if changed {
        let stroke = Stroke::new(1.0, overlay.map_or_else(|| v.text_color().gamma_multiply(0.55), |o| o.colour));
        let orig = |r: usize, c: usize| Some(project_xy(ref_sx.position(c as f64), ref_sy.position(r as f64), other_at(r, c)?).0);
        for r in pick(ref_y.len(), cursor.0) {
            draw_lines(&painter, segments((0..ref_x.len()).map(|c| orig(r, c))), stroke, false);
        }
        for c in pick(ref_x.len(), cursor.1) {
            draw_lines(&painter, segments((0..ref_y.len()).map(|r| orig(r, c))), stroke, false);
        }
    }
    let mark = crate::theme::pal().accent;
    if let Some(review) = review {
        for &r in &rs {
            for &c in &cs {
                if let Some(value) = review.height(r, c) {
                    painter.circle_filled(project(c, r, value).0, 3., mark);
                }
            }
        }
    }
    if let Some(Edges { top, left, bottom, right }) = state.selection {
        let rows = rs.iter().filter(|r| (top..=bottom).contains(*r));
        let columns: Vec<usize> = cs.iter().copied().filter(|c| (left..=right).contains(c)).collect();
        if rows.clone().count() * columns.len() <= MAX_DOTS {
            for (&r, &c) in rows.flat_map(|r| columns.iter().map(move |c| (r, c))) {
                if let Some(value) = at(r, c) {
                    surface_dot(&painter, project(c, r, value).0, 3.0);
                }
            }
        }
    }
    let cursor_point = at(cursor.0, cursor.1).map(|val| project(cursor.1, cursor.0, val).0);
    #[cfg(test)]
    {
        state.cursor_point = cursor_point;
    }
    if let Some(p) = cursor_point {
        surface_dot(&painter, p, 6.0);
        painter.circle_filled(p, 2.0, crate::theme::pal().on_accent);
    }
    if let Some(trace) = trace {
        let cells = rs.iter().flat_map(|&r| cs.iter().filter_map(move |&c| Some((r * cols + c, project(c, r, at(r, c)?).0))));
        trace.plot(&painter, |p| Some(project_fraction(p.col, p.row, p.value).0), cells);
    }
    if changed {
        let note = overlay.map_or_else(|| format!("Lines · {}", image.baseline_label()), |o| o.label.to_string());
        painter.text(rect.right_top() + Vec2::new(-6.0, 4.0), Align2::RIGHT_TOP, note, FontId::proportional(11.0), v.weak_text_color());
    }
    if let Some(drag) = &state.drag {
        let release = response.drag_stopped();
        if let Some(pos) = response.interact_pointer_pos().or_else(|| ui.input(|i| i.pointer.latest_pos()))
            && (release || response.dragged())
        {
            let (r, c) = drag.cell;
            let requested = drag.value + f64::from(drag.start.y - pos.y) * drag.per_pixel;
            let result = point_proposal(map, image, drag.cell, requested);
            let (text, colour) = match &result {
                Ok((stored, _)) => {
                    let target = project(c, r, *stored).0;
                    if let Some(p) = cursor_point {
                        painter.line_segment([p, target], Stroke::new(2., mark));
                    }
                    painter.circle_filled(target, 5., mark);
                    (format!("R{} C{}   {} to {stored} {}", r + 1, c + 1, drag.value, map.unit), v.text_color())
                }
                Err(e) => (e.clone(), v.warn_fg_color),
            };
            painter.text(rect.left_bottom() + Vec2::new(6., -4.), Align2::LEFT_BOTTOM, text, FontId::proportional(12.), colour);
            if release {
                state.cancel();
                return SurfaceAction::Release(result.map(|(_, p)| p));
            }
            return SurfaceAction::Turn;
        }
        state.drag = None;
    }
    // Consider visible mesh vertices only, choosing the nearer face on a tie.
    let nearest = |pos: Pos2| {
        let mut best = None;
        let mut distance = 12.0;
        let mut depth = f32::INFINITY;
        for &r in &rs {
            for &c in &cs {
                let Some(value) = at(r, c) else { continue };
                let (pt, z) = project(c, r, value);
                let d = pt.distance(pos);
                if d < distance || (d == distance && z < depth) {
                    distance = d;
                    depth = z;
                    best = Some(((r, c), pt, value));
                }
            }
        }
        best
    };
    if state.edit
        && response.drag_started()
        && let Some(start) = ui.input(|i| i.pointer.press_origin())
        && let Some((cell, _, value)) = nearest(start)
    {
        // The point follows the pointer. A surface drawn flat has no height to follow it by: the value then
        // changes by the whole range over a few pixels, which the readout shows before the release.
        return SurfaceAction::Start(cell, start, value, (hi - lo) / f64::from(lens.rise_px().max(8.0)));
    }
    if let Some((cell, pt, value)) = response.hover_pos().and_then(nearest) {
        if response.clicked() && state.shape.is_none() {
            return SurfaceAction::Pick(cell, ui.input(|i| i.modifiers.shift));
        }
        if state.edit || state.shape.is_some() {
            painter.circle_stroke(pt, 8., Stroke::new(1.5, mark));
            let label = format!("R{} C{}   {value} {}", cell.0 + 1, cell.1 + 1, map.unit);
            painter.text(rect.left_bottom() + Vec2::new(6., -4.), Align2::LEFT_BOTTOM, label, FontId::proportional(12.), v.text_color());
        }
    }
    if response.dragged() || wheeled { SurfaceAction::Turn } else { SurfaceAction::None }
}

/// Whether a face has a corner of under thirty degrees on screen, as one seen nearly edge-on has.
fn sharp(face: &[Pos2; 4]) -> bool {
    (0..4).any(|i| {
        let (a, b) = (face[(i + 3) % 4] - face[i], face[(i + 1) % 4] - face[i]);
        a.dot(b) > 0.0 && (a.x * b.y - a.y * b.x).abs() < 0.5 * a.length() * b.length()
    })
}

/// A short number for an axis label: no trailing zeros, at most 4 decimals.
fn axis_number(v: f64) -> String {
    if v.abs() >= 1000.0 || v.fract() == 0.0 {
        return format!("{v:.0}");
    }
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Colours for overlaid lines, told apart in light and dark.
const SLICE_COLOURS: [Color32; 8] = [
    Color32::from_rgb(31, 119, 180),
    Color32::from_rgb(214, 39, 40),
    Color32::from_rgb(44, 160, 44),
    Color32::from_rgb(148, 103, 189),
    Color32::from_rgb(255, 127, 14),
    Color32::from_rgb(23, 190, 207),
    Color32::from_rgb(140, 86, 75),
    Color32::from_rgb(227, 119, 194),
];

/// The 2D overlay (MAP-3): only the chosen rows (or columns), each in its own
/// colour, on common axes scaled to those lines alone, so one that is out of
/// line with the others shows. `reference`, if given, is drawn dashed over
/// them as the line to compare with. Clicking a point picks its cell.
pub fn slices(
    ui: &mut Ui,
    map: &MapDef,
    image: &Image,
    along: Along,
    chosen: &[usize],
    reference: Option<usize>,
    trace: Option<&Trace>,
) -> Action {
    let points = match along {
        Along::Rows => map.columns as usize,
        Along::Columns => map.rows as usize,
    };
    let what = if along == Along::Rows { "row" } else { "column" };
    let mut lines: Vec<usize> = chosen.to_vec();
    if let Some(r) = reference {
        lines.retain(|&l| l != r);
    }
    let pos = map.positions(along, image);
    let (pmin, pmax) = pos.iter().fold((f64::MAX, f64::MIN), |(a, b), &p| (a.min(p), b.max(p)));
    let value = |line: usize, i: usize| {
        let (r, c) = cell(along, line, i);
        map.value_at(image, r, c)
    };
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for &l in lines.iter().chain(reference.as_ref()) {
        for v in (0..points).filter_map(|i| value(l, i)) {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    if let Some(trace) = trace {
        (lo, hi) = trace.bounds((lo, hi));
    }
    if lo > hi {
        (lo, hi) = (0.0, 1.0);
    } else if lo == hi {
        (lo, hi) = (lo - 1.0, hi + 1.0);
    }
    let pad = (hi - lo) * 0.06;
    let (lo, hi) = (lo - pad, hi + pad);

    let size = Vec2::new(ui.available_width(), ui.available_height().max(160.0));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter_at(rect);
    let v = ui.visuals().clone();
    painter.rect_filled(rect, 2.0, v.extreme_bg_color);
    let plot = Rect::from_min_max(Pos2::new(rect.left() + 58.0, rect.top() + 24.0), Pos2::new(rect.right() - 12.0, rect.bottom() - 22.0));
    let x_of = |p: f64| if pmax > pmin { plot.left() + ((p - pmin) / (pmax - pmin)) as f32 * plot.width() } else { plot.center().x };
    let y_of = |val: f64| plot.bottom() - ((val - lo) / (hi - lo)) as f32 * plot.height();
    let font = FontId::monospace(10.0);
    let grid_col = v.widgets.noninteractive.bg_stroke.color;
    for k in 0..=4 {
        let val = lo + (hi - lo) * k as f64 / 4.0;
        let y = y_of(val);
        painter.hline(plot.x_range(), y, Stroke::new(0.5, grid_col));
        painter.text(Pos2::new(plot.left() - 4.0, y), Align2::RIGHT_CENTER, fmt(val), font.clone(), v.weak_text_color());
    }
    let mut last_label = f32::MIN;
    for &p in &pos {
        let x = x_of(p);
        painter.vline(x, plot.y_range(), Stroke::new(0.5, grid_col));
        if tick_fits(x, last_label) {
            painter.text(Pos2::new(x, plot.bottom() + 3.0), Align2::CENTER_TOP, fmt(p), font.clone(), v.weak_text_color());
            last_label = x;
        }
    }
    let pts = |line: usize| segments((0..points).map(|i| value(line, i).map(|val| Pos2::new(x_of(pos[i]), y_of(val)))));
    // Legend along the top, then the lines.
    let mut x = plot.left();
    if let Some(r) = reference {
        let g = painter.layout_no_wrap(format!("- - {what} {} (reference)", r + 1), font.clone(), v.text_color());
        let w = g.size().x;
        painter.galley(Pos2::new(x, rect.top() + 5.0), g, v.text_color());
        x += w + 14.0;
    }
    for (k, &l) in lines.iter().enumerate() {
        let col = SLICE_COLOURS[k % SLICE_COLOURS.len()];
        if x < plot.right() - 40.0 {
            let g = painter.layout_no_wrap(format!("— {what} {}", l + 1), font.clone(), col);
            let w = g.size().x;
            painter.galley(Pos2::new(x, rect.top() + 5.0), g, col);
            x += w + 12.0;
        }
        let p = pts(l);
        for q in p.iter().flatten() {
            painter.circle_filled(*q, 2.5, col);
        }
        draw_lines(&painter, p, Stroke::new(1.6, col), false);
    }
    if let Some(r) = reference {
        draw_lines(&painter, pts(r), Stroke::new(2., v.text_color()), true);
    }
    if lines.is_empty() && reference.is_none() {
        painter.text(
            plot.center(),
            Align2::CENTER_CENTER,
            format!("Select the {what}s to overlay"),
            FontId::proportional(12.0),
            v.weak_text_color(),
        );
    }
    if let Some(trace) = trace {
        let cells = lines.iter().chain(reference.as_ref()).flat_map(|&line| {
            let pos = &pos;
            (0..points).filter_map(move |i| {
                let (r, c) = cell(along, line, i);
                Some((r * map.columns as usize + c, Pos2::new(x_of(pos[i]), y_of(value(line, i)?))))
            })
        });
        trace.plot(
            &painter,
            |p| {
                let (index, line) = if along == Along::Rows { (p.col, p.row) } else { (p.row, p.col) };
                let line = line.round() as usize;
                if (!chosen.contains(&line) && reference != Some(line)) || !(lo..=hi).contains(&p.value) {
                    return None;
                }
                Some(Pos2::new(x_of(coordinate(&pos, index)?), y_of(p.value)))
            },
            cells,
        );
    }
    // The nearest point under the pointer, for the readout and a click.
    let nearest = |at: Pos2| -> Option<(usize, usize)> {
        let mut best: Option<((usize, usize), f32)> = None;
        for &l in lines.iter().chain(reference.as_ref()) {
            for i in 0..points {
                if let Some(val) = value(l, i) {
                    let d = Pos2::new(x_of(pos[i]), y_of(val)).distance(at);
                    if d < 10.0 && best.is_none_or(|b| d < b.1) {
                        best = Some((cell(along, l, i), d));
                    }
                }
            }
        }
        best.map(|b| b.0)
    };
    if let Some((r, c)) = response.hover_pos().and_then(nearest)
        && let Some(val) = map.value_at(image, r, c)
    {
        let i = if along == Along::Rows { c } else { r };
        painter.text(
            Pos2::new(plot.right(), rect.top() + 5.0),
            Align2::RIGHT_TOP,
            format!("row {} column {}  ·  at {}  ·  {} {}", r + 1, c + 1, fmt(pos[i]), fmt(val), map.unit),
            font,
            v.text_color(),
        );
    }
    if response.clicked()
        && let Some(c) = response.interact_pointer_pos().and_then(nearest)
    {
        return Action::Pick { cell: c, extend: false };
    }
    Action::None
}

#[cfg(test)]
mod surface_tests {
    use super::*;
    use le_core::DataMode;

    #[test]
    fn physical_vertices_and_fractional_trace_points_share_their_projection() {
        let x = Spacing::new(&[0., 10., 100.], true);
        assert_eq!(x.position(1.), 0.1);
        assert_eq!(x.position(1.5), 0.55);
        assert_eq!(Spacing::new(&[100., 90., 0.], true).position(1.), 0.1);
        for axis in [[0., 0., 10.], [1., 2., 1.], [0., f64::NAN, 3.]] {
            let x = Spacing::new(&axis, true);
            assert!(!x.physical);
            assert_eq!(x.position(1.), 0.5);
        }
        assert_eq!(Spacing::new(&[0., 10., 100.], false).position(1.), 0.5);
    }

    #[test]
    fn physical_reference_uses_its_own_breakpoints_in_a_shared_domain() {
        let (now, old) = Spacing::pair(&[0., 50., 100.], &[0., 10., 100.], true);
        assert_eq!((now.position(1.), old.position(1.)), (0.5, 0.1));
        let (now, old) = Spacing::pair(&[100., 50., 0.], &[0., 10., 100., 200.], true);
        assert_eq!(now.position(0.), old.position(2.));
        assert_eq!(old.position(3.), 0.);
        assert_eq!(old.position(0.), 1.);
    }

    #[test]
    fn invalid_values_break_the_curve() {
        let a = Pos2::new(1., 1.);
        let b = Pos2::new(3., 3.);
        assert_eq!(segments([Some(a), None, Some(b)]), vec![vec![a], vec![b]]);
        assert!(segments([None, Some(Pos2::new(f32::NAN, 1.))]).is_empty());
    }

    #[test]
    fn surface_preview_is_read_only_quantized_and_bounds_checked() {
        let mut map = MapDef::new("Test", "e", 0, 2, 2, DataMode::U8);
        let image = Image::new(vec![1, 2, 3, 4]);
        let (actual, proposal) = point_proposal(&map, &image, (1, 0), 4.7).unwrap();
        assert_eq!(actual, 5.);
        assert_eq!(proposal.patches.len(), 1);
        assert_eq!(proposal.patches[0].offset, 2);
        assert_eq!(image.data(), [1, 2, 3, 4]);
        assert!(point_proposal(&map, &image, (1, 0), -5.).is_err());
        map.bounds.max = Some(4.);
        assert!(point_proposal(&map, &image, (1, 0), 5.).is_err());
    }
}
