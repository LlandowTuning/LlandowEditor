//! Value transfer behind "Import changes" (SPEC3 CMP-5…CMP-7).
//!
//! The typical job: a Stage 1 tune on one ECU (the **donor**, compared against
//! its own original) is carried over to a slightly different ECU's stock file
//! (the **recipient**). For each map the donor changed, the recipient gets:
//!
//! | Mode | Recipient value |
//! |---|---|
//! | Absolute | donor edited |
//! | Difference | recipient original + (donor edited − donor original) |
//! | Percent | recipient original × (donor edited / donor original) |
//!
//! Values are worked in engineering units (factor and offset applied, bit
//! fields and strides read through [`MapDef`]). The result is an ordinary
//! [`Proposal`] against the recipient's current image, quantised and clamped by
//! the edit module, plus a report per cell for the preview.
//!
//! When the donor's and recipient's axes differ, an [`AxisPolicy`] says what
//! to do: refuse, go by index (same size only), or interpolate the donor onto
//! the recipient's breakpoints (bilinear for tables, linear for curves), holding
//! cells outside the donor's range at its edge with a warning.
//!
//! [`plan`] puts several maps together: it skips what cannot be carried over,
//! with a reason, and gives one combined [`Proposal`] that applies as one step.
//! A value transfer never writes an axis.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::ops::Range;

use crate::edit::{Patch, Proposal};
use crate::maps::{AxisDir, AxisSource, MapDef, Shape};

use crate::Image;

mod units;
pub(crate) use units::ratio_refusal;
pub use units::{UnitReview, unit_review};

/// How a donor change becomes a recipient value (CMP-6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The donor's edited value.
    Absolute,
    /// Recipient original plus the donor's change.
    Difference,
    /// Recipient original times the donor's ratio. Only on a ratio scale.
    Percent,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Absolute => "absolute",
            Mode::Difference => "difference",
            Mode::Percent => "percent",
        }
    }
}

/// What to do when the donor's and recipient's axes differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AxisPolicy {
    /// Skip the map.
    #[default]
    Refuse,
    /// Cell by cell, ignoring the breakpoints. Same size only.
    ByIndex,
    /// Sample the donor at the recipient's breakpoints.
    Interpolate,
}

impl AxisPolicy {
    pub fn label(self) -> &'static str {
        match self {
            AxisPolicy::Refuse => "refuse",
            AxisPolicy::ByIndex => "by index",
            AxisPolicy::Interpolate => "interpolate",
        }
    }
}

/// The choices for one map.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub mode: Mode,
    pub axes: AxisPolicy,
    /// Set when the quantity is not on a ratio scale (a temperature in °C, an
    /// angle, a signed correction): Percent is then refused with this reason.
    pub not_ratio_scale: Option<String>,
    /// Also set the cells the donor did not change. Off by default: only the
    /// donor's changes are carried over, and the recipient keeps the rest.
    pub all_cells: bool,
    /// Only cells where the donor's value is above the recipient's current one.
    /// With `only_below` too, only cells where the two differ.
    pub only_above: bool,
    /// Only cells where the donor's value is below the recipient's current one.
    pub only_below: bool,
    /// Explicit consent for this pair's conversions or unverified labels.
    /// A mismatched quantity or unsafe percentage can never be overridden.
    pub units_reviewed: bool,
    /// If supplied, the donor baseline has its own definition and layout.
    /// Its bytes still come from Sides::donor_original.
    pub original_map: Option<std::sync::Arc<MapDef>>,
}

impl Options {
    pub fn new(mode: Mode) -> Options {
        Options {
            mode,
            axes: AxisPolicy::Refuse,
            not_ratio_scale: None,
            all_cells: false,
            only_above: false,
            only_below: false,
            units_reviewed: false,
            original_map: None,
        }
    }

    pub fn axes(mut self, axes: AxisPolicy) -> Options {
        self.axes = axes;
        self
    }

    /// Keep only the cells whose donor value is above and/or below the recipient's.
    pub fn only(mut self, above: bool, below: bool) -> Options {
        self.only_above = above;
        self.only_below = below;
        self
    }

    pub fn review_units(mut self, reviewed: bool) -> Options {
        self.units_reviewed = reviewed;
        self
    }
}

/// Why a cell gets no value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CellRefusal {
    /// Percent needs a non-zero donor original.
    ZeroOriginal,
    /// The recipient cannot turn the value back into stored bytes (a formula with no way back).
    NotWritable(String),
}

impl fmt::Display for CellRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CellRefusal::ZeroOriginal => f.write_str("the donor original is 0, so there is no percentage to carry over"),
            CellRefusal::NotWritable(why) => f.write_str(why),
        }
    }
}

/// The value one cell gets (CMP-6). Percent is refused when the donor original is 0.
///
/// Donor 100 → 110 Nm onto a recipient original of 80 Nm gives 110 (absolute),
/// 90 (difference) or 88 (percent).
pub fn transfer_value(mode: Mode, donor_original: f64, donor_edited: f64, recipient_original: f64) -> Result<f64, CellRefusal> {
    match mode {
        Mode::Absolute => Ok(donor_edited),
        Mode::Difference => Ok(recipient_original + (donor_edited - donor_original)),
        Mode::Percent if donor_original == 0.0 => Err(CellRefusal::ZeroOriginal),
        Mode::Percent => Ok(recipient_original * (donor_edited / donor_original)),
    }
}

/// The four files of an import (CMP-5). Map values are read from each image's
/// current bytes (`data()`), so each version is its own [`Image`].
#[derive(Clone, Copy)]
pub struct Sides<'a> {
    pub donor_original: &'a Image,
    pub donor_edited: &'a Image,
    pub recipient_original: &'a Image,
    /// The recipient's working state: the proposal is made against it.
    pub recipient_current: &'a Image,
}

/// How the donor's cells reach the recipient's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// The axes are equal: cell by cell.
    CellByCell,
    /// The axes differ, the size is the same, and the caller chose by index.
    ByIndex,
    /// The donor was sampled at the recipient's breakpoints.
    Interpolated,
}

/// How a donor map's axes compare with the recipient's, to say which
/// [`AxisPolicy`] choices make sense.
#[derive(Clone, Debug, PartialEq)]
pub enum AxisMatch {
    /// Same size and breakpoints: no choice needed.
    Equal,
    /// The donor matches the current grid, but B's Original had other coordinates.
    RecipientMoved,
    /// Same size, different breakpoints: Refuse, ByIndex or Interpolate.
    SameSize,
    /// Different size: Refuse or Interpolate.
    DifferentSize,
    /// Cannot be lined up at all (different shapes).
    Incompatible(String),
}

/// One recipient cell in the preview.
#[derive(Clone, Debug, PartialEq)]
pub struct CellReport {
    pub row: usize,
    pub col: usize,
    /// Byte offset of the cell's word in the recipient image.
    pub offset: usize,
    /// The donor's values for this cell; sampled when interpolated.
    pub donor_original: f64,
    pub donor_edited: f64,
    pub recipient_original: f64,
    /// What the recipient holds now, shown beside the proposal (CMP-6).
    pub recipient_current: f64,
    /// The value worked out, before quantisation. `None` when refused.
    pub proposed: Option<f64>,
    /// The value the cell will hold: rounded to what it stores, and clamped.
    pub stored: Option<f64>,
    /// The proposed value was outside what the cell holds.
    pub clamped: bool,
    pub refused: Option<CellRefusal>,
    /// The recipient breakpoint is outside the donor's axis range: the donor
    /// was held at its edge.
    pub outside_donor: bool,
}

/// One map's transfer, not yet applied.
#[derive(Clone, Debug, PartialEq)]
pub struct MapTransfer {
    pub mode: Mode,
    pub placement: Placement,
    /// The cells considered: those the donor changed (or all, with `all_cells`).
    pub cells: Vec<CellReport>,
    /// Against the recipient's current image. Refused cells are left out.
    pub proposal: Proposal,
    /// Cells refused (Percent at a zero donor original).
    pub refused: usize,
    pub warnings: Vec<String>,
}

impl MapTransfer {
    /// The cells that will get a value, as (byte offset, value) for `propose_values`.
    pub fn values(&self) -> Vec<(usize, f64)> {
        self.cells.iter().filter_map(|c| c.proposed.map(|v| (c.offset, v))).collect()
    }
}

/// Why a map is not carried over.
#[derive(Clone, Debug, PartialEq)]
pub enum SkipReason {
    /// No recipient map was found for the donor map.
    NoMatch,
    /// The maps cannot hold the same quantity, or a map does not fit its file.
    IncompatibleStorage(String),
    /// The axes differ and the policy refuses, or cannot be followed.
    Axes(String),
    /// Percent on a quantity the caller says is not on a ratio scale.
    NotRatioScale(String),
    /// Percent refused for these cells (row, column), whose donor original is 0.
    PercentAtZero(Vec<(usize, usize)>),
    /// Its destination bytes overlap another item's (by index in the plan).
    Overlap { with: usize, bytes: Range<usize> },
    /// Its values are axis breakpoints of these other recipient maps, and a
    /// value transfer never writes an axis.
    WritesAxisOf(Vec<String>),
}

impl fmt::Display for SkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SkipReason::NoMatch => f.write_str("no matching map in the recipient"),
            SkipReason::IncompatibleStorage(s) => write!(f, "incompatible: {s}"),
            SkipReason::Axes(s) => write!(f, "axes: {s}"),
            SkipReason::NotRatioScale(s) => write!(f, "percent refused: {s}"),
            SkipReason::PercentAtZero(cells) => write!(
                f,
                "percent refused for {} cell{} whose donor original is 0 ({})",
                cells.len(),
                if cells.len() == 1 { "" } else { "s" },
                cell_list(cells)
            ),
            SkipReason::Overlap { with, bytes } => {
                write!(f, "its bytes {:X}h–{:X}h overlap item {} of this import", bytes.start, bytes.end.saturating_sub(1), with + 1)
            }
            SkipReason::WritesAxisOf(names) => write!(f, "its values are axis breakpoints of {}", names.join(", ")),
        }
    }
}

/// "row 1 column 4, row 2 column 4", at most eight then "and N more". 1-based.
fn cell_list(cells: &[(usize, usize)]) -> String {
    const SHOWN: usize = 8;
    let mut s: Vec<String> = cells.iter().take(SHOWN).map(|(r, c)| format!("row {} column {}", r + 1, c + 1)).collect();
    if cells.len() > SHOWN {
        s.push(format!("and {} more", cells.len() - SHOWN));
    }
    s.join(", ")
}

/// A map's values, row after row, read from an image. Unreadable cells refuse.
fn grid(map: &MapDef, image: &Image, which: &str, review: Option<&UnitReview>) -> Result<Vec<f64>, SkipReason> {
    let mut out = Vec::with_capacity(map.cells());
    for r in 0..map.rows as usize {
        for c in 0..map.columns as usize {
            let v = map.raw_at(image, r, c).map(|raw| {
                let value = map.value_of(raw);
                review.map_or(value, |u| u.convert_value(value))
            });
            match v {
                Some(v) if v.is_finite() => out.push(v),
                Some(_) => {
                    return Err(SkipReason::IncompatibleStorage(format!(
                        "{} in the {which} holds a value that is not a number at row {} column {}",
                        map.name,
                        r + 1,
                        c + 1
                    )));
                }
                None => return Err(SkipReason::IncompatibleStorage(format!("{} runs past the end of the {which}", map.name))),
            }
        }
    }
    Ok(out)
}

/// The X and Y breakpoints of a map in an image.
fn axes_of(map: &MapDef, image: &Image) -> [Vec<f64>; 2] {
    [map.axis_values(AxisDir::X, image), map.axis_values(AxisDir::Y, image)]
}

fn donor_axes(map: &MapDef, image: &Image, review: &UnitReview) -> [Vec<f64>; 2] {
    let mut axes = axes_of(map, image);
    for (dir, values) in [AxisDir::X, AxisDir::Y].into_iter().zip(&mut axes) {
        for value in values {
            *value = review.convert_axis(dir, *value);
        }
    }
    axes
}

fn close(a: f64, b: f64) -> bool {
    crate::compare::physical_delta(a, b) == 0.0
}

fn axes_equal(a: &[Vec<f64>; 2], b: &[Vec<f64>; 2]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.len() == y.len() && x.iter().zip(y).all(|(p, q)| close(*p, *q)))
}

/// A curve's direction, or `None` for a value or a table.
fn curve_dir(map: &MapDef) -> Option<AxisDir> {
    match map.shape() {
        Shape::Curve if map.rows == 1 => Some(AxisDir::X),
        Shape::Curve => Some(AxisDir::Y),
        _ => None,
    }
}

fn shapes_compatible(donor: &MapDef, recipient: &MapDef) -> Result<(), String> {
    match (donor.shape(), recipient.shape()) {
        (a, b) if a != b => Err(format!("{} is a {}, {} a {}", donor.name, shape_word(a), recipient.name, shape_word(b))),
        (Shape::Curve, Shape::Curve) if curve_dir(donor) != curve_dir(recipient) => Err(format!(
            "{} runs along {}, {} along {}",
            donor.name,
            curve_dir(donor).unwrap().label(),
            recipient.name,
            curve_dir(recipient).unwrap().label()
        )),
        _ => Ok(()),
    }
}

fn shape_word(s: Shape) -> &'static str {
    match s {
        Shape::Value => "single value",
        Shape::Curve => "curve",
        Shape::Table => "table",
    }
}

/// How the donor map's axes (in the donor original and edited files) compare
/// with the recipient's (in its current file).
pub fn axis_match(donor: &MapDef, recipient: &MapDef, sides: &Sides) -> AxisMatch {
    axis_match_from(donor, donor, recipient, sides)
}

/// Compare all three coordinate grids without borrowing the edited map's
/// storage layout to read a baseline from another project.
pub fn axis_match_from(original: &MapDef, donor: &MapDef, recipient: &MapDef, sides: &Sides) -> AxisMatch {
    if let Err(e) = shapes_compatible(original, recipient) {
        return AxisMatch::Incompatible(e);
    }
    if let Err(e) = shapes_compatible(donor, recipient) {
        return AxisMatch::Incompatible(e);
    }
    let review = match unit_review(donor, recipient) {
        Ok(review) => review,
        Err(e) => return AxisMatch::Incompatible(e.to_string()),
    };
    let Ok(stock) = unit_review(original, recipient) else {
        return AxisMatch::Incompatible("Incompatible stock units or states".into());
    };
    let d_orig = donor_axes(original, sides.donor_original, &stock);
    let d_new = donor_axes(donor, sides.donor_edited, &review);
    let r = axes_of(recipient, sides.recipient_current);
    match compare_axes(&d_orig, &d_new, &r) {
        AxisMatch::Equal if !axes_equal(&axes_of(recipient, sides.recipient_original), &r) => AxisMatch::RecipientMoved,
        other => other,
    }
}

fn compare_axes(d_orig: &[Vec<f64>; 2], d_new: &[Vec<f64>; 2], r: &[Vec<f64>; 2]) -> AxisMatch {
    if [d_orig, d_new, r].iter().any(|axes| axes.iter().flatten().any(|v| !v.is_finite())) {
        return AxisMatch::Incompatible("an axis contains unreadable breakpoints".into());
    }
    if [d_orig, d_new].iter().any(|ax| ax.iter().zip(r).any(|(a, b)| a.len() != b.len())) {
        return AxisMatch::DifferentSize;
    }
    if axes_equal(d_orig, r) && axes_equal(d_orig, d_new) { AxisMatch::Equal } else { AxisMatch::SameSize }
}

/// Where `v` falls on `axis` (rising or falling): the two breakpoints either
/// side, how far between them, and whether it was outside and held at the edge.
fn locate(axis: &[f64], v: f64) -> Location {
    let n = axis.len();
    if n <= 1 {
        return (0, 0, 0.0, n == 1 && !close(v, axis[0]));
    }
    let s = if axis[n - 1] >= axis[0] { 1.0 } else { -1.0 };
    let key = |x: f64| x * s;
    let k = key(v);
    if k < key(axis[0]) && !close(v, axis[0]) {
        return (0, 0, 0.0, true);
    }
    if k > key(axis[n - 1]) && !close(v, axis[n - 1]) {
        return (n - 1, n - 1, 0.0, true);
    }
    for i in 0..n - 1 {
        let (a, b) = (key(axis[i]), key(axis[i + 1]));
        if k <= b || i == n - 2 {
            let t = if b > a { ((k - a) / (b - a)).clamp(0.0, 1.0) } else { 0.0 };
            return (i, i + 1, t, false);
        }
    }
    unreachable!()
}

/// A grid (row after row, `cols` wide) sampled at (y, x) bilinearly.
fn sample(grid: &[f64], cols: usize, ys: &[f64], xs: &[f64], y: f64, x: f64) -> (f64, bool) {
    sample_at(grid, cols, locate(ys, y), locate(xs, x))
}

type Location = (usize, usize, f64, bool);

fn sample_at(grid: &[f64], cols: usize, (r0, r1, ty, oy): Location, (c0, c1, tx, ox): Location) -> (f64, bool) {
    let at = |r: usize, c: usize| grid[r * cols + c];
    let top = at(r0, c0) + (at(r0, c1) - at(r0, c0)) * tx;
    let bottom = at(r1, c0) + (at(r1, c1) - at(r1, c0)) * tx;
    (top + (bottom - top) * ty, oy || ox)
}

/// An axis that can be interpolated by: real breakpoints that rise or fall throughout.
fn check_interpolable(map: &MapDef, dir: AxisDir, values: &[f64], file: &str) -> Result<(), String> {
    if values.len() <= 1 {
        return if values.iter().all(|v| v.is_finite()) { Ok(()) } else { Err(format!("Unreadable {} breakpoint in {file}", dir.label())) };
    }
    if matches!(map.axis(dir).source, AxisSource::Index) {
        return Err(format!("{} has no {} breakpoints to interpolate by", map.name, dir.label()));
    }
    let rising = values.windows(2).all(|w| w[1] > w[0]);
    let falling = values.windows(2).all(|w| w[1] < w[0]);
    if values.iter().any(|v| !v.is_finite()) || !(rising || falling) {
        return Err(format!("the {} axis of {} in the {file} does not rise or fall throughout", dir.label(), map.name));
    }
    Ok(())
}

/// Resolve each current breakpoint against B's Original once. An unchanged
/// dimension is addressed by index, even if the other one has moved. Never
/// extrapolate a stock value outside the recorded range.
fn recipient_locations(map: &MapDef, original: &[Vec<f64>; 2], current: &[Vec<f64>; 2]) -> Result<[Vec<Location>; 2], SkipReason> {
    let mut locations = [Vec::new(), Vec::new()];
    for (i, dir) in [AxisDir::X, AxisDir::Y].into_iter().enumerate() {
        let (old, now) = (&original[i], &current[i]);
        if old.iter().zip(now).all(|(&a, &b)| close(a, b)) {
            locations[i] = (0..now.len()).map(|j| (j, j, 0., false)).collect();
            continue;
        }
        check_interpolable(map, dir, old, "recipient Original").map_err(SkipReason::Axes)?;
        check_interpolable(map, dir, now, "recipient").map_err(SkipReason::Axes)?;
        for &coordinate in now {
            let location = locate(old, coordinate);
            if location.3 {
                return Err(SkipReason::Axes(format!(
                    "{} breakpoint {coordinate} is outside the recipient Original. Review the axis before a relative transfer.",
                    dir.label()
                )));
            }
            locations[i].push(location);
        }
    }
    Ok(locations)
}

/// Carry one map's changes over (CMP-6). Nothing is changed: the result holds
/// a proposal against `sides.recipient_current` and a report per cell.
///
/// Refused cells (Percent at a zero donor original) are reported and left out
/// of the proposal; [`plan`] skips a map that has any.
pub fn transfer_map(donor: &MapDef, recipient: &MapDef, sides: &Sides, opts: &Options) -> Result<MapTransfer, SkipReason> {
    if let (Mode::Percent, Some(why)) = (opts.mode, &opts.not_ratio_scale) {
        return Err(SkipReason::NotRatioScale(why.clone()));
    }
    shapes_compatible(donor, recipient).map_err(SkipReason::Axes)?;
    if opts.mode == Mode::Percent
        && let Some(why) = units::ratio_refusal(donor).or_else(|| units::ratio_refusal(recipient))
    {
        return Err(SkipReason::NotRatioScale(why));
    }
    let original = opts.original_map.as_deref().unwrap_or(donor);
    shapes_compatible(original, recipient).map_err(SkipReason::Axes)?;
    let (review, stock) = review_sources(donor, recipient, opts.original_map.as_deref())?;
    let original_review = stock.as_ref().unwrap_or(&review);
    if review.discrete() && (opts.mode != Mode::Absolute || opts.axes == AxisPolicy::Interpolate) {
        return Err(SkipReason::IncompatibleStorage("Named states require absolute transfer without interpolation".into()));
    }
    if let (Mode::Percent, Some(why)) = (opts.mode, &review.ratio_refusal) {
        return Err(SkipReason::NotRatioScale(why.clone()));
    }
    let mut warnings: Vec<_> = review.conversions.iter().chain(&review.unknown).cloned().collect();
    if !review.unlabelled.is_empty() {
        warnings.push(format!("{} unlabelled on both maps. Verify that the scales agree.", review.unlabelled.join(", ")));
    }
    if review.needs_review() && !opts.units_reviewed {
        return Err(SkipReason::IncompatibleStorage(format!("review units first: {}", warnings.join(" · "))));
    }
    let d_orig = grid(original, sides.donor_original, "donor original", Some(original_review))?;
    let d_new = grid(donor, sides.donor_edited, "donor version", Some(&review))?;
    let r_orig = grid(recipient, sides.recipient_original, "recipient original", None)?;
    let r_cur = grid(recipient, sides.recipient_current, "recipient's working file", None)?;

    let dax_orig = donor_axes(original, sides.donor_original, original_review);
    let dax_new = donor_axes(donor, sides.donor_edited, &review);
    let rax = axes_of(recipient, sides.recipient_current);
    let recipient_positions = if opts.mode == Mode::Absolute {
        None
    } else {
        let original_axes = axes_of(recipient, sides.recipient_original);
        if axes_equal(&original_axes, &rax) {
            None
        } else {
            warnings.push("Recipient breakpoints changed. B-ref samples the recipient Original at the current coordinates.".into());
            Some(recipient_locations(recipient, &original_axes, &rax)?)
        }
    };
    let donor_moved_axes = !axes_equal(&dax_orig, &dax_new);
    if donor_moved_axes {
        warnings.push(format!("the donor changed the axes of {}; only its values are carried over, never its axes", donor.name));
    }

    let placement = match compare_axes(&dax_orig, &dax_new, &rax) {
        AxisMatch::Equal => Placement::CellByCell,
        AxisMatch::Incompatible(e) => return Err(SkipReason::Axes(e)),
        m => {
            let size = m == AxisMatch::DifferentSize;
            let what = if size {
                format!("{} is {} and {} is {}", donor.name, donor.size_text(), recipient.name, recipient.size_text())
            } else if donor_moved_axes {
                "the donor changed its breakpoints".to_string()
            } else {
                "the breakpoints differ".to_string()
            };
            match opts.axes {
                AxisPolicy::Refuse => return Err(SkipReason::Axes(what)),
                AxisPolicy::ByIndex if size => return Err(SkipReason::Axes(format!("{what}; by index needs the same size"))),
                AxisPolicy::ByIndex => {
                    warnings.push(format!("{what}; cells are carried over by index, not by breakpoint"));
                    Placement::ByIndex
                }
                AxisPolicy::Interpolate => Placement::Interpolated,
            }
        }
    };

    if placement == Placement::Interpolated {
        for (i, dir) in [AxisDir::X, AxisDir::Y].into_iter().enumerate() {
            let check = || -> Result<(), String> {
                check_interpolable(original, dir, &dax_orig[i], "donor original")?;
                check_interpolable(donor, dir, &dax_new[i], "donor version")?;
                check_interpolable(recipient, dir, &rax[i], "recipient")
            };
            check().map_err(SkipReason::Axes)?;
        }
    }

    let (rows, cols) = (recipient.rows as usize, recipient.columns as usize);
    let dcols = donor.columns as usize;
    let mut cells = Vec::new();
    let mut outside = Vec::new();
    let mut preserved = 0;
    let mut refused = 0;
    for r in 0..rows {
        for c in 0..cols {
            let i = r * cols + c;
            let (d_o, d_n, out) = match placement {
                Placement::CellByCell | Placement::ByIndex => (d_orig[i], d_new[i], false),
                Placement::Interpolated => {
                    let (x, y) = (rax[0][c], rax[1][r]);
                    let (o, out_o) = sample(&d_orig, original.columns as usize, &dax_orig[1], &dax_orig[0], y, x);
                    let (n, out_n) = sample(&d_new, dcols, &dax_new[1], &dax_new[0], y, x);
                    if opts.original_map.is_some() && (out_o || out_n) {
                        return Err(SkipReason::Axes("Target point outside the independent stock or edited map".into()));
                    }
                    (o, n, out_o || out_n)
                }
            };
            if out {
                outside.push((r, c));
            }
            let changed = !close(d_o, d_n);
            if !changed && !opts.all_cells {
                continue;
            }
            let ro = match &recipient_positions {
                Some([x, y]) => sample_at(&r_orig, cols, y[r], x[c]).0,
                None => r_orig[i],
            };
            let rc = r_cur[i];
            if (opts.only_above || opts.only_below)
                && !(opts.only_above && d_n > rc && !close(d_n, rc) || opts.only_below && d_n < rc && !close(d_n, rc))
            {
                continue;
            }
            if opts.original_map.is_some()
                && (recipient.raw_at(sides.recipient_original, r, c) != recipient.raw_at(sides.recipient_current, r, c) || !close(ro, rc))
            {
                preserved += 1;
                continue;
            }
            // A cell the donor left alone keeps the recipient original (also
            // Percent at 0 → 0, where there is no ratio but nothing changed).
            let result = if !changed && opts.mode != Mode::Absolute { Ok(ro) } else { transfer_value(opts.mode, d_o, d_n, ro) };
            let offset = recipient.cell_offset(r, c);
            let mut cell = CellReport {
                row: r,
                col: c,
                offset,
                donor_original: d_o,
                donor_edited: d_n,
                recipient_original: ro,
                recipient_current: rc,
                proposed: None,
                stored: None,
                clamped: false,
                refused: None,
                outside_donor: out,
            };
            match result {
                Ok(v) => match recipient.try_raw_for(v) {
                    Ok((raw, clamped)) => {
                        cell.proposed = Some(v);
                        cell.stored = Some(recipient.value_of(raw));
                        cell.clamped = clamped;
                    }
                    Err(e) => {
                        refused += 1;
                        cell.refused = Some(CellRefusal::NotWritable(e));
                    }
                },
                Err(e) => {
                    refused += 1;
                    cell.refused = Some(e);
                }
            }
            cells.push(cell);
        }
    }
    if preserved > 0 {
        warnings.push(format!("Preserved {preserved} changed target cells"));
    }
    if !outside.is_empty() {
        warnings.push(format!(
            "{} recipient cell{} of {} lie outside the donor's axis range and take the donor's edge value: {}",
            outside.len(),
            if outside.len() == 1 { "" } else { "s" },
            recipient.name,
            cell_list(&outside)
        ));
    }
    let label = format!("import {} ({})", recipient.name, opts.mode.label());
    let mut t = MapTransfer { mode: opts.mode, placement, cells, proposal: empty(label.clone()), refused, warnings };
    t.proposal = recipient.propose_values(sides.recipient_current, &t.values(), label).map_err(SkipReason::IncompatibleStorage)?;
    Ok(t)
}

fn empty(label: String) -> Proposal {
    Proposal { label, patches: Vec::new(), cells: 0, clamped: 0, merge_key: None }
}

/// One map to carry over.
#[derive(Clone, Debug)]
pub struct PlanItem<'a> {
    pub donor: &'a MapDef,
    /// The matching recipient map; `None` when none was found.
    pub recipient: Option<&'a MapDef>,
    pub options: Options,
}

/// Another recipient map that reads the same axis as an item's map. The
/// transfer does not write it; this is for the preview (CMP-7).
#[derive(Clone, Debug, PartialEq)]
pub struct SharedAxis {
    pub dir: AxisDir,
    /// Names of the other maps that use those breakpoints.
    pub with: Vec<String>,
}

/// An item that will be carried over.
#[derive(Clone, Debug)]
pub struct Planned {
    /// Its place in the items given to [`plan`].
    pub index: usize,
    pub donor_name: String,
    pub recipient_name: String,
    /// The destination byte ranges: the words of the cells that change, sorted
    /// and joined where they touch.
    pub ranges: Vec<Range<usize>>,
    /// The map's report. Its proposal is worked after the items before it, as
    /// the combined proposal is; apply only [`TransferPlan::proposal`].
    pub transfer: MapTransfer,
    pub shared_axes: Vec<SharedAxis>,
}

/// An item left out, with the reason.
#[derive(Clone, Debug, PartialEq)]
pub struct Skipped {
    pub index: usize,
    pub donor_name: String,
    pub reason: SkipReason,
}

/// Several maps carried over together (CMP-7).
#[derive(Clone, Debug)]
pub struct TransferPlan {
    pub planned: Vec<Planned>,
    pub skipped: Vec<Skipped>,
    /// Every planned item's changes as one proposal against the recipient's
    /// current image: one undo step.
    pub proposal: Proposal,
}

impl TransferPlan {
    /// One-line description for a preview.
    pub fn summary(&self) -> String {
        let mut s = format!("{} map{} to import", self.planned.len(), if self.planned.len() == 1 { "" } else { "s" });
        if !self.skipped.is_empty() {
            s.push_str(&format!(", {} skipped", self.skipped.len()));
        }
        s.push_str(&format!("; {}", self.proposal.summary()));
        s
    }
}

/// Byte ranges of each cell of a map, sorted and not merged.
fn cell_words(map: &MapDef, cells: impl Iterator<Item = (usize, usize)>) -> Vec<Range<usize>> {
    let w = map.width();
    let mut v: Vec<Range<usize>> = cells.map(|(r, c)| map.cell_offset(r, c)).map(|s| s..s + w).collect();
    v.sort_by_key(|r| r.start);
    v.dedup();
    v
}

/// The first bytes two items' destination cells both cover. Bit fields of the
/// same words that use different bits do not collide.
fn destinations_meet(a: &MapDef, ac: &[Range<usize>], b: &MapDef, bc: &[Range<usize>]) -> Option<Range<usize>> {
    if a.element_id != b.element_id {
        return None;
    }
    let fields = a.shared_field_mask(b);
    // Bit fields need the original word boundaries to align their masks.
    let ranges = fields.is_none().then(|| (merged(ac), merged(bc)));
    let (ac, bc) = match &ranges {
        Some((x, y)) => (x.as_slice(), y.as_slice()),
        None => (ac, bc),
    };
    let (mut i, mut j) = (0, 0);
    while i < ac.len() && j < bc.len() {
        let (x, y) = (&ac[i], &bc[j]);
        let (s, e) = (x.start.max(y.start), x.end.min(y.end));
        if let Some(mask) = fields
            && x == y
        {
            if mask != 0 {
                // Name only the destination bytes containing shared bits.
                let first = mask.trailing_zeros() as usize / 8;
                let end = 4 - mask.leading_zeros() as usize / 8;
                return Some(s + first..s + end);
            }
        } else if s < e {
            return Some(s..e);
        }
        if x.end <= y.end {
            i += 1;
        } else {
            j += 1;
        }
    }
    None
}

/// The pairs of items that can clash, lower position first and in order: their
/// destination bytes meet (found by one sweep along each element), or their maps
/// start at the same address, as two items of one map do even with no cells.
fn may_meet(items: &[(&MapDef, &[Range<usize>])]) -> BTreeSet<(usize, usize)> {
    let mut pairs = BTreeSet::new();
    let mut starts: HashMap<(&str, u64), Vec<usize>> = HashMap::new();
    let mut runs: Vec<(&str, usize, usize, usize)> = Vec::new();
    for (i, &(map, dest)) in items.iter().enumerate() {
        let same = starts.entry((&map.element_id, map.address)).or_default();
        pairs.extend(same.iter().map(|&earlier| (earlier, i)));
        same.push(i);
        runs.extend(merged(dest).into_iter().map(|r| (map.element_id.as_str(), r.start, r.end, i)));
    }
    runs.sort_unstable();
    for (n, &(element, _, end, i)) in runs.iter().enumerate() {
        for &(_, _, _, j) in runs[n + 1..].iter().take_while(|r| r.0 == element && r.1 < end) {
            if i != j {
                pairs.insert((i.min(j), i.max(j)));
            }
        }
    }
    pairs
}

/// Sorted ranges joined where they touch.
fn merged(v: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for r in v {
        match out.last_mut() {
            Some(last) if last.end >= r.start => last.end = last.end.max(r.end),
            _ => out.push(r.clone()),
        }
    }
    out
}

/// Plan carrying several maps over (CMP-7). `recipient_maps` is every map of
/// the recipient (enabled packs), to find shared axes.
///
/// Items are skipped, with a reason, when there is no match, the storage or
/// axes do not allow it, Percent is refused, their values are another map's
/// axis, or their destination bytes overlap another item's (both are skipped:
/// which should win is not ours to guess). The rest are combined into one
/// proposal, worked in order on a copy of the recipient so that bit fields of
/// the same words combine.
pub fn plan(items: &[PlanItem], sides: &Sides, recipient_maps: &[MapDef]) -> TransferPlan {
    let mut skipped = Vec::new();
    // Adds to `names` the maps other than `recipient` whose axes read any of
    // `bytes`, in map order, each name once. An element is indexed when first asked.
    let mut indexes = HashMap::new();
    let mut add_axis_users = |recipient: &MapDef, bytes: &Range<usize>, names: &mut Vec<String>| {
        let index =
            indexes.entry(recipient.element_id.clone()).or_insert_with(|| MapDef::axis_index(recipient_maps, &recipient.element_id));
        for (at, _) in index.users(bytes) {
            let m = &recipient_maps[at];
            if m != recipient && !names.contains(&m.name) {
                names.push(m.name.clone());
            }
        }
    };
    let mut ok: Vec<(usize, &MapDef, MapTransfer, Vec<Range<usize>>)> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let skip = |reason| Skipped { index, donor_name: item.donor.name.clone(), reason };
        let Some(recipient) = item.recipient else {
            skipped.push(skip(SkipReason::NoMatch));
            continue;
        };
        let t = match transfer_map(item.donor, recipient, sides, &item.options) {
            Ok(t) => t,
            Err(reason) => {
                skipped.push(skip(reason));
                continue;
            }
        };
        if t.refused > 0 {
            let cells = t.cells.iter().filter(|c| c.refused.is_some()).map(|c| (c.row, c.col)).collect();
            skipped.push(skip(SkipReason::PercentAtZero(cells)));
            continue;
        }
        let dest = cell_words(recipient, t.cells.iter().map(|c| (c.row, c.col)));
        // An inferred destination can carry the same ID as an unrelated
        // definition in another pack. Only exclude the definition itself.
        let mut axis_of: Vec<String> = Vec::new();
        for r in &dest {
            add_axis_users(recipient, r, &mut axis_of);
        }
        if !axis_of.is_empty() {
            skipped.push(skip(SkipReason::WritesAxisOf(axis_of)));
            continue;
        }
        ok.push((index, recipient, t, dest));
    }

    // Overlaps between items: both sides are skipped.
    let mut clash: Vec<Option<(usize, Range<usize>)>> = vec![None; ok.len()];
    // In pair order, so each item keeps its clash with the earliest other one.
    let dests: Vec<(&MapDef, &[Range<usize>])> = ok.iter().map(|o| (o.1, o.3.as_slice())).collect();
    for (i, j) in may_meet(&dests) {
        let (a, b) = (ok[i].1, ok[j].1);
        let hit = if a == b {
            ok[i].3.first().or(ok[j].3.first()).cloned().or_else(|| Some(a.extent()))
        } else {
            destinations_meet(a, &ok[i].3, b, &ok[j].3)
        };
        if let Some(bytes) = hit {
            clash[i].get_or_insert((ok[j].0, bytes.clone()));
            clash[j].get_or_insert((ok[i].0, bytes));
        }
    }

    let mut scratch = Image::new(sides.recipient_current.data().to_vec());
    let mut planned = Vec::new();
    let (mut cells, mut clamped) = (0, 0);
    for ((index, recipient, mut t, _), clash) in ok.into_iter().zip(clash) {
        if let Some((with, bytes)) = clash {
            skipped.push(Skipped { index, donor_name: items[index].donor.name.clone(), reason: SkipReason::Overlap { with, bytes } });
            continue;
        }
        // Worked again on the copy, so words shared with earlier items keep their changes.
        match recipient.propose_values(&scratch, &t.values(), t.proposal.label.clone()) {
            Ok(p) => t.proposal = p,
            Err(e) => {
                skipped.push(Skipped { index, donor_name: items[index].donor.name.clone(), reason: SkipReason::IncompatibleStorage(e) });
                continue;
            }
        }
        for p in &t.proposal.patches {
            scratch.write(p.offset, &p.after);
        }
        cells += t.proposal.cells;
        clamped += t.proposal.clamped;
        let mut ranges: Vec<Range<usize>> = t.proposal.patches.iter().map(|p| p.offset..p.offset + p.after.len()).collect();
        ranges.sort_by_key(|r| r.start);
        let mut shared_axes = Vec::new();
        for dir in [AxisDir::X, AxisDir::Y] {
            let mut with: Vec<String> = Vec::new();
            for r in recipient.axis_ranges(dir) {
                add_axis_users(recipient, &r, &mut with);
            }
            if !with.is_empty() {
                shared_axes.push(SharedAxis { dir, with });
            }
        }
        planned.push(Planned {
            index,
            donor_name: items[index].donor.name.clone(),
            recipient_name: recipient.name.clone(),
            ranges,
            transfer: t,
            shared_axes,
        });
    }
    skipped.sort_by_key(|s| s.index);

    let label = format!("import changes: {} map{}", planned.len(), if planned.len() == 1 { "" } else { "s" });
    let proposal = Proposal { label, patches: diff_runs(sides.recipient_current.data(), scratch.data()), cells, clamped, merge_key: None };
    TransferPlan { planned, skipped, proposal }
}

/// The runs of bytes where `after` differs from `before` (same length).
fn diff_runs(before: &[u8], after: &[u8]) -> Vec<Patch> {
    let mut out: Vec<Patch> = Vec::new();
    for (i, (&b, &a)) in before.iter().zip(after).enumerate() {
        if a == b {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.offset + last.after.len() == i => {
                last.before.push(b);
                last.after.push(a);
            }
            _ => out.push(Patch { offset: i, before: vec![b], after: vec![a] }),
        }
    }
    out
}

/// Keep both conversion steps visible and require one explicit review of
/// all three sources. Each input is converted directly to the target unit.
pub fn review_sources(
    donor: &MapDef,
    recipient: &MapDef,
    original: Option<&MapDef>,
) -> Result<(UnitReview, Option<UnitReview>), SkipReason> {
    let mut review = unit_review(donor, recipient)?;
    let stock = original.map(|m| unit_review(m, recipient)).transpose()?;
    if let Some(base) = &stock {
        if base.discrete() || review.discrete() {
            return Err(SkipReason::IncompatibleStorage("Independent baseline differences require numeric maps".into()));
        }
        let note = |v: &String| format!("Stock → target · {v}");
        review.conversions.extend(base.conversions.iter().map(note));
        review.unknown.extend(base.unknown.iter().map(note));
        review.unlabelled.extend(base.unlabelled.iter().map(note));
        if review.ratio_refusal.is_none() {
            review.ratio_refusal.clone_from(&base.ratio_refusal);
        }
    }
    Ok((review, stock))
}

#[cfg(test)]
mod tests;
