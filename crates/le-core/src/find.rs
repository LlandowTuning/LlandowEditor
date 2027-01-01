//! Find and replace over cells (SPEC3 HEX-12).
//!
//! A [`Query`] is compiled against the view it is typed in, so cells have the
//! view's width, byte order, sign and (in decimal) factor. The pattern is one
//! token per cell, separated by spaces:
//!
//! | token        | matches                                                     |
//! |--------------|-------------------------------------------------------------|
//! | `3F`         | that value (hex in Hex mode, the shown number in Decimal)    |
//! | `?` / `??`   | any cell                                                    |
//! | `?F`, `1?3?` | Hex only: `?` stands for one nibble                         |
//! | `11/22/33`   | any of these                                                |
//! | `>10`, `<20`, `>10<20` | a value above, below or between (exclusive)       |
//!
//! Text mode searches for the characters typed, optionally ignoring case.
//! Tolerance widens every exact value by an amount down and up; "monotonic"
//! keeps only hits whose cells strictly rise or fall. With a minimum run
//! length, monotonic search instead finds every run of at least that many
//! cells that strictly rise (or fall), each cell passing the one-token
//! pattern if there is one: axes, mostly.
//!
//! A [`Scope`] narrows where: an address range, the selection, the overview's
//! code guess, and inside or outside defined maps of some shapes.
//!
//! Plain byte patterns go through `memchr::memmem`; others are anchored on
//! their longest run of exact cells where there is one, and otherwise checked
//! at every cell.

use std::collections::HashSet;
use std::ops::Range;

use memchr::memmem;

use crate::edit::{Patch, Proposal, raw_for};
use crate::maps::{MapDef, Shape};
use crate::overview::{BLOCK, Class};
use crate::view::DataView;
use crate::{DataMode, Image, decode};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    #[default]
    Hex,
    Decimal,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Monotonic {
    #[default]
    Off,
    Rising,
    Falling,
}

/// Which parts of the image to search, by the overview's rough classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum CodeScope {
    #[default]
    Everywhere,
    OnlyCode,
    OutsideCode,
}

#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Query {
    pub text: String,
    pub kind: Kind,
    pub match_case: bool,
    /// How far below and above an exact value still counts.
    pub tolerance_down: f64,
    pub tolerance_up: f64,
    pub monotonic: Monotonic,
    /// Only at cell starts (relative to the view's origin), not at every byte.
    pub aligned: bool,
    /// With `monotonic` on: find runs of at least this many cells instead of
    /// matching the pattern cell by cell. 0 is off.
    pub run_min: usize,
    /// Search the original (baseline) bytes, not the working ones.
    pub original: bool,
}

/// Which map shapes count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Shapes {
    pub value: bool,
    pub curve: bool,
    pub table: bool,
}

impl Default for Shapes {
    fn default() -> Self {
        Shapes { value: true, curve: true, table: true }
    }
}

impl Shapes {
    pub fn has(self, shape: Shape) -> bool {
        match shape {
            Shape::Value => self.value,
            Shape::Curve => self.curve,
            Shape::Table => self.table,
        }
    }
}

/// Hits by where they lie relative to the defined maps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MapScope {
    #[default]
    Anywhere,
    /// Wholly inside the values of a map of one of these shapes.
    Inside(Shapes),
    /// Touching no map's values.
    Outside,
}

#[derive(Clone, Debug, PartialEq)]
enum Test {
    Any,
    /// `(raw & mask) == value`. A whole-cell exact value has every mask bit set.
    Bits {
        value: u32,
        mask: u32,
    },
    /// The number (raw number in Hex mode, shown value in Decimal) is within `lo..=hi`
    /// or strictly between when `strict`.
    Within {
        lo: f64,
        hi: f64,
        strict: bool,
    },
    Either(Vec<Test>),
    /// Text: one byte, folded to lower case when the case is ignored.
    Byte(u8),
}

/// A query ready to run.
#[derive(Clone, Debug)]
pub struct Compiled {
    tests: Vec<Test>,
    alternatives: Vec<Vec<Test>>,
    kind: Kind,
    mode: DataMode,
    signed: bool,
    view: DataView,
    /// Bytes per cell (1 for text).
    width: usize,
    fold_case: bool,
    monotonic: Monotonic,
    aligned: bool,
    /// Runs of at least this many cells (monotonic run search), 0 when off.
    run_min: usize,
    original: bool,
    /// The longest run of whole exact cells: its bytes and the index of its first cell.
    anchor: Option<(Vec<u8>, usize)>,
}

impl Compiled {
    /// Bytes a hit covers.
    pub fn len(&self) -> usize {
        self.tests.len() * self.width
    }

    pub fn is_empty(&self) -> bool {
        self.tests.is_empty()
    }

    pub fn width(&self) -> usize {
        self.width
    }

    /// Whether this finds monotonic runs (hits of differing lengths).
    pub fn finds_runs(&self) -> bool {
        self.run_min > 0
    }

    /// The bytes this query searches: the working ones or the original.
    pub fn source<'a>(&self, image: &'a Image) -> &'a [u8] {
        if self.original { image.original() } else { image.data() }
    }

    fn number(&self, raw: u32) -> f64 {
        match self.kind {
            Kind::Decimal => self.view.value(raw),
            _ => self.mode.number(raw, self.signed),
        }
    }

    fn test(&self, t: &Test, bytes: &[u8], at: usize) -> bool {
        match t {
            Test::Any => true,
            Test::Byte(b) => bytes.get(at).is_some_and(|&x| if self.fold_case { x.to_ascii_lowercase() == *b } else { x == *b }),
            _ => match decode(bytes, at, self.mode) {
                None => false,
                Some(raw) => self.test_raw(t, raw),
            },
        }
    }

    fn test_raw(&self, t: &Test, raw: u32) -> bool {
        match t {
            Test::Any => true,
            Test::Bits { value, mask } => raw & mask == *value,
            Test::Within { lo, hi, strict } => {
                let n = self.number(raw);
                if *strict { n > *lo && n < *hi } else { n >= *lo && n <= *hi }
            }
            Test::Either(ts) => ts.iter().any(|t| self.test_raw(t, raw)),
            Test::Byte(_) => false,
        }
    }

    /// Does the pattern match at `start`?
    pub fn matches_at(&self, bytes: &[u8], start: usize) -> bool {
        if start.checked_add(self.len()).is_none_or(|end| end > bytes.len()) {
            return false;
        }
        let w = self.width;
        let matches = |tests: &Vec<Test>| tests.iter().enumerate().all(|(i, t)| self.test(t, bytes, start + i * w));
        if !matches(&self.tests) && !self.alternatives.iter().any(matches) {
            return false;
        }
        if self.monotonic == Monotonic::Off || self.kind == Kind::Text {
            return true;
        }
        let mut prev: Option<f64> = None;
        for i in 0..self.tests.len() {
            let n = self.number(decode(bytes, start + i * w, self.mode).unwrap_or(0));
            if let Some(p) = prev {
                let ok = if self.monotonic == Monotonic::Rising { n > p } else { n < p };
                if !ok {
                    return false;
                }
            }
            prev = Some(n);
        }
        true
    }
}

/// Compile `q` for cells as `view` shows them.
pub fn compile(q: &Query, view: &DataView) -> Result<Compiled, String> {
    let kind = q.kind;
    let (mode, width) = if kind == Kind::Text { (DataMode::U8, 1) } else { (view.mode, view.mode.width()) };
    let mut c = Compiled {
        tests: Vec::new(),
        alternatives: Vec::new(),
        kind,
        mode,
        signed: view.signed,
        view: view.clone(),
        width,
        fold_case: kind == Kind::Text && !q.match_case,
        monotonic: q.monotonic,
        aligned: q.aligned && kind != Kind::Text,
        run_min: if q.monotonic != Monotonic::Off && kind != Kind::Text { q.run_min } else { 0 },
        original: q.original,
        anchor: None,
    };
    if q.tolerance_down < 0.0 || q.tolerance_up < 0.0 {
        return Err("tolerances are distances: give them without a sign".into());
    }
    if kind == Kind::Text {
        if q.text.is_empty() {
            return Err("type something to find".into());
        }
        if !q.text.is_ascii() {
            return Err("text search covers plain ASCII characters".into());
        }
        c.tests = q.text.bytes().map(|b| Test::Byte(if c.fold_case { b.to_ascii_lowercase() } else { b })).collect();
    } else if c.run_min > 0 {
        if c.run_min < 2 {
            return Err("a run is at least 2 values".into());
        }
        // One condition for every cell of the run, or none.
        let mut tokens = q.text.split_whitespace();
        let test = match tokens.next() {
            Some(t) => parse_token(t, &c, q)?,
            None => Test::Any,
        };
        if tokens.next().is_some() {
            return Err("for runs, give at most one condition (such as >0), which every value must meet".into());
        }
        // Cells are where the view puts them.
        c.aligned = true;
        c.tests = vec![test];
        return Ok(c);
    } else {
        // Slashes inside a token still mean per-cell choices. Quoting
        // a whole branch binds the choices across cells, including masks.
        let mut rest = q.text.trim();
        let quoted = rest.starts_with('"');
        loop {
            let branch = if quoted {
                let (part, tail) = rest.strip_prefix('"').and_then(|s| s.split_once('"')).ok_or("Quote each complete alternative.")?;
                rest = tail.trim_start();
                part
            } else {
                rest
            };
            let tests = branch.split_whitespace().map(|t| parse_token(t, &c, q)).collect::<Result<Vec<_>, _>>()?;
            if tests.is_empty() {
                return Err("type something to find".into());
            }
            if tests.iter().all(|t| *t == Test::Any) {
                return Err("the pattern needs at least one value, not only ?".into());
            }
            if c.tests.is_empty() {
                c.tests = tests;
            } else if tests.len() == c.tests.len() {
                c.alternatives.push(tests);
            } else {
                return Err("Whole alternatives must span the same number of cells.".into());
            }
            if !quoted || rest.is_empty() {
                break;
            }
            rest = rest.strip_prefix('/').ok_or("Separate quoted patterns with /.")?.trim_start();
        }
        // A literal anchor for only the first branch would lose matches.
        if !c.alternatives.is_empty() {
            return Ok(c);
        }
    }
    c.anchor = anchor(&c);
    Ok(c)
}

fn full_mask(mode: DataMode) -> u32 {
    if mode.width() == 4 { u32::MAX } else { (1u32 << (mode.width() * 8)) - 1 }
}

fn parse_token(token: &str, c: &Compiled, q: &Query) -> Result<Test, String> {
    if token.is_empty() {
        return Err("Missing value in choice.".into());
    }
    if token.chars().all(|ch| ch == '?') {
        return Ok(Test::Any);
    }
    if token.contains('/') {
        let parts = token.split('/').map(|p| parse_token(p, c, q)).collect::<Result<Vec<_>, _>>()?;
        return Ok(Test::Either(parts));
    }
    if token.starts_with('>') || token.starts_with('<') {
        let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
        let mut rest = token;
        while !rest.is_empty() {
            let greater = rest.starts_with('>');
            if !greater && !rest.starts_with('<') {
                return Err(format!("\"{token}\": write ranges as >10, <20 or >10<20"));
            }
            let body = &rest[1..];
            let end = body.find(['>', '<']).unwrap_or(body.len());
            let n = number(&body[..end], c, token)?;
            if greater {
                lo = n
            } else {
                hi = n
            }
            rest = &body[end..];
        }
        if lo >= hi {
            return Err(format!("\"{token}\": nothing lies between those"));
        }
        return Ok(Test::Within { lo, hi, strict: true });
    }
    match c.kind {
        Kind::Hex => {
            let digits = token.strip_prefix("0x").or_else(|| token.strip_prefix("0X")).or_else(|| token.strip_prefix('$')).unwrap_or(token);
            let max = c.width * 2;
            if digits.is_empty() || digits.len() > max {
                return Err(format!("\"{token}\": a {}-bit cell has at most {max} hex digits", c.width * 8));
            }
            let (mut value, mut mask) = (0u32, 0u32);
            for ch in digits.chars() {
                value <<= 4;
                mask <<= 4;
                match ch {
                    '?' => {}
                    _ => {
                        let d = ch.to_digit(16).ok_or_else(|| format!("\"{token}\" is not hex (use ? for any digit)"))?;
                        value |= d;
                        mask |= 0xF;
                    }
                }
            }
            // Digits not typed at the left are zero, as a number would be.
            mask |= full_mask(c.mode) & !((1u64 << (digits.len() * 4)) - 1) as u32;
            let tolerant = q.tolerance_down > 0.0 || q.tolerance_up > 0.0;
            if tolerant && mask == full_mask(c.mode) {
                let n = c.mode.number(value, c.signed);
                return Ok(Test::Within { lo: n - q.tolerance_down, hi: n + q.tolerance_up, strict: false });
            }
            Ok(Test::Bits { value, mask })
        }
        Kind::Decimal => {
            let n = number(token, c, token)?;
            // Equal as shown: within half of the last digit shown, plus any tolerance.
            let half = 0.5 * 10f64.powi(-(c.view.digits() as i32));
            Ok(Test::Within { lo: n - half - q.tolerance_down, hi: n + half + q.tolerance_up, strict: false })
        }
        Kind::Text => unreachable!("text is not split into tokens"),
    }
}

/// A number in a range token: hex in Hex mode (as the stored number), decimal otherwise.
fn number(text: &str, c: &Compiled, token: &str) -> Result<f64, String> {
    let bad = || format!("\"{token}\" is not a number");
    match c.kind {
        Kind::Hex => {
            let (neg, digits) = match text.strip_prefix('-') {
                Some(d) => (true, d),
                None => (false, text),
            };
            let digits = digits.strip_prefix("0x").unwrap_or(digits);
            let n = u64::from_str_radix(digits, 16).map_err(|_| bad())? as f64;
            Ok(if neg { -n } else { n })
        }
        _ => text.replace(',', ".").parse::<f64>().map_err(|_| bad()),
    }
}

/// The longest run of whole exact cells, as bytes, for a fast first pass.
fn anchor(c: &Compiled) -> Option<(Vec<u8>, usize)> {
    if c.fold_case {
        return None;
    }
    let exact = |t: &Test| match t {
        Test::Bits { value, mask } if *mask == full_mask(c.mode) => {
            let mut b = vec![0u8; c.width];
            c.mode.encode(*value, &mut b);
            Some(b)
        }
        Test::Byte(b) => Some(vec![*b]),
        _ => None,
    };
    let mut best: Option<(Vec<u8>, usize)> = None;
    let mut i = 0;
    while i < c.tests.len() {
        let start = i;
        let mut bytes = Vec::new();
        while let Some(b) = c.tests.get(i).and_then(exact) {
            bytes.extend(b);
            i += 1;
        }
        if !bytes.is_empty() && best.as_ref().is_none_or(|(b, _)| bytes.len() > b.len()) {
            best = Some((bytes, start));
        }
        i = i.max(start + 1);
    }
    best
}

/// Where to look.
#[derive(Clone, Debug, Default)]
pub struct Scope<'a> {
    /// The offset of a cell start (the view's origin), for aligned searches.
    pub phase: usize,
    /// Only hits wholly inside one of these ranges (the selection), sorted.
    pub within: Option<&'a [Range<usize>]>,
    /// Only hits wholly inside these addresses.
    pub range: Option<Range<usize>>,
    pub code: CodeScope,
    pub classes: Option<&'a [Class]>,
    /// The defined maps' values and shapes, for `map_scope`.
    pub maps: Option<&'a [(Range<usize>, Shape)]>,
    pub map_scope: MapScope,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// Start offsets, ascending.
    pub starts: Vec<usize>,
    /// Bytes each hit covers, when they differ (runs); empty when every hit is
    /// [`Compiled::len`] long.
    pub lens: Vec<usize>,
    /// More hits than the limit existed.
    pub truncated: bool,
}

impl Found {
    /// The bytes of hit `i`.
    pub fn range(&self, i: usize, c: &Compiled) -> Range<usize> {
        let s = self.starts[i];
        s..s + self.lens.get(i).copied().unwrap_or(c.len())
    }
}

/// Sorted ranges, merged where they touch or overlap.
fn merged(mut v: Vec<Range<usize>>) -> Vec<Range<usize>> {
    v.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(v.len());
    for r in v.into_iter().filter(|r| !r.is_empty()) {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// `start..start + len` lies wholly inside one of the sorted, disjoint `ranges`.
fn inside(ranges: &[Range<usize>], start: usize, len: usize) -> bool {
    let i = ranges.partition_point(|r| r.end <= start);
    ranges.get(i).is_some_and(|r| r.start <= start && start + len <= r.end)
}

/// `start..start + len` shares a byte with one of the sorted, disjoint `ranges`.
fn touches(ranges: &[Range<usize>], start: usize, len: usize) -> bool {
    let i = ranges.partition_point(|r| r.end <= start);
    ranges.get(i).is_some_and(|r| r.start < start + len)
}

/// The values of every map, with its shape, for [`Scope::maps`].
pub fn map_areas<'a>(maps: impl IntoIterator<Item = &'a MapDef>) -> Vec<(Range<usize>, Shape)> {
    maps.into_iter().flat_map(|m| m.cell_ranges().into_iter().map(move |range| (range, m.shape()))).collect()
}

/// The parts of a [`Scope`] that do not depend on the pattern, ready to test.
struct Filter<'a> {
    scope: &'a Scope<'a>,
    /// The map areas that count, merged once.
    map_in: Option<Vec<Range<usize>>>,
    map_out: Option<Vec<Range<usize>>>,
}

impl<'a> Filter<'a> {
    fn new(scope: &'a Scope<'a>) -> Self {
        let (map_in, map_out) = match (scope.maps, scope.map_scope) {
            (Some(maps), MapScope::Inside(shapes)) => {
                (Some(merged(maps.iter().filter(|(_, s)| shapes.has(*s)).map(|(r, _)| r.clone()).collect())), None)
            }
            (Some(maps), MapScope::Outside) => (None, Some(merged(maps.iter().map(|(r, _)| r.clone()).collect()))),
            // Inside maps when there are none: nothing qualifies.
            (None, MapScope::Inside(_)) => (Some(Vec::new()), None),
            _ => (None, None),
        };
        Filter { scope, map_in, map_out }
    }

    /// Anything to test beyond the range.
    fn narrows(&self) -> bool {
        self.scope.within.is_some() || self.scope.classes.is_some() || self.map_in.is_some() || self.map_out.is_some()
    }

    /// Whether `len` bytes at `start` lie where the scope allows, leaving the pattern aside.
    fn allows(&self, start: usize, len: usize) -> bool {
        let scope = self.scope;
        if scope.within.is_some_and(|ranges| !inside(ranges, start, len)) {
            return false;
        }
        if let (Some(classes), code) = (scope.classes, scope.code) {
            let is_code = classes.get(start / BLOCK) == Some(&Class::Code);
            if (code == CodeScope::OnlyCode && !is_code) || (code == CodeScope::OutsideCode && is_code) {
                return false;
            }
        }
        if self.map_in.as_ref().is_some_and(|areas| !inside(areas, start, len)) {
            return false;
        }
        !self.map_out.as_ref().is_some_and(|areas| touches(areas, start, len))
    }
}

/// Which elements to search (ADR-5): the one shown, or every element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ElementScope {
    #[default]
    Current,
    All,
}

/// Search with one current element's scope. Other elements have no supplied
/// maps or program classification. Never silently broaden these filters.
/// For a separate scope per memory use [`find_in_scoped_elements`].
pub fn find_in_elements(
    c: &Compiled,
    elements: &[&[u8]],
    current: usize,
    which: ElementScope,
    scope: &Scope,
    limit: usize,
) -> Vec<(usize, Found)> {
    let entries = elements.iter().enumerate().filter(|(i, _)| which == ElementScope::All || *i == current).map(|(i, &bytes)| {
        let scoped = if i == current {
            scope.clone()
        } else {
            Scope { phase: scope.phase, range: scope.range.clone(), map_scope: scope.map_scope, code: scope.code, ..Scope::default() }
        };
        (i, bytes, scoped)
    });
    find_in_scoped_elements(c, entries, limit)
}

/// The result keeps the memory index and individual offsets. The limit is
/// shared across memories. A required but unavailable scope yields no hits.
pub fn find_in_scoped_elements<'a>(
    c: &Compiled,
    elements: impl IntoIterator<Item = (usize, &'a [u8], Scope<'a>)>,
    limit: usize,
) -> Vec<(usize, Found)> {
    let mut out = Vec::new();
    let mut left = limit;
    for (i, bytes, scope) in elements {
        let found = if (scope.map_scope != MapScope::Anywhere && scope.maps.is_none())
            || (scope.code != CodeScope::Everywhere && scope.classes.is_none())
        {
            Found::default()
        } else {
            find_all(c, bytes, &scope, left)
        };
        left -= found.starts.len();
        let full = found.truncated;
        out.push((i, found));
        if full || left == 0 {
            break;
        }
    }
    out
}

/// Which way a difference goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Direction {
    #[default]
    Any,
    /// The value is higher than in the baseline.
    Up,
    Down,
}

/// Difference search: cells whose value differs from the baseline by an
/// amount, in a direction ("difference search").
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DiffQuery {
    pub direction: Direction,
    /// The change is at least this large (0: any change)…
    pub at_least: f64,
    /// …and at most this large, if set.
    pub at_most: Option<f64>,
    /// Amounts are percent of the baseline value, not shown units.
    pub percent: bool,
}

impl DiffQuery {
    /// Whether a cell that was `was` and is `now` (as shown) qualifies.
    pub fn accepts(&self, was: f64, now: f64) -> bool {
        let delta = now - was;
        if delta.is_nan() {
            // A float became or stayed NaN: a change of unknown size and direction.
            return self.direction == Direction::Any && self.at_least == 0.0 && self.at_most.is_none();
        }
        match self.direction {
            Direction::Up if delta <= 0.0 => return false,
            Direction::Down if delta >= 0.0 => return false,
            _ => {}
        }
        let amount = if self.percent {
            if was == 0.0 { if delta == 0.0 { 0.0 } else { f64::INFINITY } } else { (delta / was * 100.0).abs() }
        } else {
            delta.abs()
        };
        if self.at_least == 0.0 && amount == 0.0 {
            // The bytes differ but the shown value does not (a float's -0, a factor that rounds).
            return self.direction == Direction::Any;
        }
        amount >= self.at_least && self.at_most.is_none_or(|m| amount <= m)
    }
}

/// Every cell (the view's width, from the scope's phase) whose bytes differ
/// between `current` and `baseline` and whose shown values change as `q`
/// asks, at most `limit`. Each hit is one cell long.
pub fn find_differences(current: &[u8], baseline: &[u8], view: &DataView, q: &DiffQuery, scope: &Scope, limit: usize) -> Found {
    // Equal stretches this long are skipped in one comparison. A multiple of every cell width.
    const CHUNK: usize = 256;
    let mut found = Found::default();
    let n = current.len().min(baseline.len());
    let (lo, hi) = match &scope.range {
        Some(r) => (r.start.min(n), r.end.min(n)),
        None => (0, n),
    };
    let w = view.mode.width();
    let phase = scope.phase % w;
    let filter = Filter::new(scope);
    let narrowed = filter.narrows();
    let mut at = lo + (phase + w - lo % w) % w;
    while at + w <= hi {
        let end = (at + CHUNK).min(hi);
        if end - at == CHUNK && current[at..end] == baseline[at..end] {
            at = end;
            continue;
        }
        let mut cell = at;
        while cell < end && cell + w <= hi {
            if current[cell..cell + w] != baseline[cell..cell + w] && (!narrowed || filter.allows(cell, w)) {
                let (now, was) = (decode(current, cell, view.mode).unwrap_or(0), decode(baseline, cell, view.mode).unwrap_or(0));
                if q.accepts(view.value(was), view.value(now)) {
                    if found.starts.len() == limit {
                        found.truncated = true;
                        return found;
                    }
                    found.starts.push(cell);
                }
            }
            cell += w;
        }
        at = cell;
    }
    found
}

/// Every hit of `c` in `bytes`, at most `limit`.
pub fn find_all(c: &Compiled, bytes: &[u8], scope: &Scope, limit: usize) -> Found {
    let mut found = Found::default();
    // The range: hits may neither start before it nor run past it.
    let (lo, hi) = match &scope.range {
        Some(r) => (r.start.min(bytes.len()), r.end.min(bytes.len())),
        None => (0, bytes.len()),
    };
    let bytes = &bytes[..hi];
    let len = c.len();
    if len == 0 || lo + len > hi {
        return found;
    }
    let w = c.width;
    let phase = scope.phase % w;
    let filter = Filter::new(scope);
    let allowed = |start: usize, len: usize| filter.allows(start, len);
    // The first cell start at or after `lo`.
    let first_cell = lo + (phase + w - lo % w) % w;
    if c.run_min > 0 {
        runs(c, bytes, first_cell, &allowed, limit, &mut found);
        return found;
    }
    // Most searches narrow nothing: skip the scope checks then.
    let narrowed = filter.narrows();
    let keep = |start: usize| -> bool {
        if c.aligned && start % w != phase {
            return false;
        }
        c.matches_at(bytes, start) && (!narrowed || allowed(start, len))
    };
    let push = |start: usize, found: &mut Found| -> bool {
        if found.starts.len() == limit {
            found.truncated = true;
            return false;
        }
        found.starts.push(start);
        true
    };
    match &c.anchor {
        Some((pattern, cell)) => {
            // The anchor sits `back` bytes into a hit, so hits starting at `lo` have it at `lo + back`.
            let back = cell * w;
            let finder = memmem::Finder::new(pattern);
            let mut from = lo + back;
            // A failed suffix, alignment or scope check can still leave a valid
            // match inside this anchor. Only replacement skips overlapping hits.
            while let Some(pos) = finder.find(&bytes[from..]) {
                let start = from + pos - back;
                if keep(start) && !push(start, &mut found) {
                    break;
                }
                from += pos + 1;
            }
        }
        None => {
            let (first, step) = if c.aligned { (first_cell, w) } else { (lo, 1) };
            let mut start = first;
            while start + len <= bytes.len() {
                if keep(start) && !push(start, &mut found) {
                    break;
                }
                start += step;
            }
        }
    }
    found
}

/// Runs of at least `c.run_min` cells from `first` on, each meeting the
/// condition and lying in scope, that strictly rise (or fall). Each run is one
/// hit, as long as the run.
fn runs(c: &Compiled, bytes: &[u8], first: usize, allowed: &dyn Fn(usize, usize) -> bool, limit: usize, found: &mut Found) {
    let w = c.width;
    let rising = c.monotonic == Monotonic::Rising;
    let test = &c.tests[0];
    // Start, cells so far, last value.
    let mut run: Option<(usize, usize, f64)> = None;
    let close = |run: Option<(usize, usize, f64)>, found: &mut Found| -> bool {
        match run {
            Some((start, cells, _)) if cells >= c.run_min => {
                if found.starts.len() == limit {
                    found.truncated = true;
                    return false;
                }
                found.starts.push(start);
                found.lens.push(cells * w);
                true
            }
            _ => true,
        }
    };
    let mut at = first;
    while at + w <= bytes.len() {
        let raw = decode(bytes, at, c.mode).unwrap_or(0);
        if !(c.test_raw(test, raw) && allowed(at, w)) {
            if !close(run.take(), found) {
                return;
            }
        } else {
            let n = c.number(raw);
            run = match run {
                Some((s, k, p)) if (rising && n > p) || (!rising && n < p) => Some((s, k + 1, n)),
                other => {
                    if !close(other, found) {
                        return;
                    }
                    Some((at, 1, n))
                }
            };
        }
        at += w;
    }
    close(run, found);
}

/// One replacement per cell: keep it, or set the bits in `mask` to `value`.
#[derive(Clone, Debug, PartialEq)]
pub struct Replacement {
    cells: Vec<Option<(u32, u32)>>,
    text: bool,
}

/// Read the replacement for `c`'s hits: as many tokens as the pattern has
/// cells, `?` keeping a cell (or, in Hex, one nibble). In Text mode, the
/// same number of characters.
pub fn replacement(c: &Compiled, text: &str) -> Result<Replacement, String> {
    let n = c.tests.len();
    if c.kind == Kind::Text {
        if !text.is_ascii() || text.len() != n {
            return Err(format!("the replacement needs exactly {n} plain characters, as the file never changes length"));
        }
        return Ok(Replacement { cells: text.bytes().map(|b| Some((b as u32, 0xFF))).collect(), text: true });
    }
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.len() != n {
        return Err(format!("the replacement needs {n} value{} (one per cell; ? keeps a cell)", if n == 1 { "" } else { "s" }));
    }
    let full = full_mask(c.mode);
    let mut cells = Vec::with_capacity(n);
    for t in tokens {
        if t.chars().all(|ch| ch == '?') {
            cells.push(None);
            continue;
        }
        cells.push(Some(match c.kind {
            Kind::Hex => match parse_token(t, c, &Query::default())? {
                Test::Bits { value, mask } => (value, mask),
                _ => return Err(format!("\"{t}\": a replacement is a value, not a range or choice")),
            },
            _ => {
                let v = number(t, c, t)?;
                let (raw, clamped) = raw_for(&c.view, v);
                if clamped {
                    return Err(format!("\"{t}\" does not fit in the cell"));
                }
                (raw, full)
            }
        }));
    }
    Ok(Replacement { cells, text: false })
}

/// The edit that writes `r` over each hit, as one undoable proposal.
pub fn replace(c: &Compiled, bytes: &[u8], hits: &[usize], r: &Replacement) -> Proposal {
    replacement_review(c, bytes, hits, r).0
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReplaceCounts {
    pub matched: usize,
    pub applicable: usize,
    pub overlapping: usize,
    pub unchanged: usize,
    pub invalid: usize,
}

pub fn replacement_review(c: &Compiled, bytes: &[u8], hits: &[usize], r: &Replacement) -> (Proposal, ReplaceCounts) {
    let mut counts = ReplaceCounts { matched: hits.len(), ..Default::default() };
    let w = c.width;
    let mode = if r.text { DataMode::U8 } else { c.mode };
    let mut p = Proposal {
        label: format!("replace {} hit{}", hits.len(), if hits.len() == 1 { "" } else { "s" }),
        patches: Vec::new(),
        cells: 0,
        clamped: 0,
        merge_key: None,
    };
    let mut buf = [0u8; 4];
    let mut last_end = 0;
    for &start in hits {
        // Overlapping hits: the first one wins.
        if !c.matches_at(bytes, start) || r.cells.len() != c.tests.len() {
            counts.invalid += 1;
            continue;
        }
        if start < last_end {
            counts.overlapping += 1;
            continue;
        }
        last_end = start + c.len();
        let before = p.cells;
        for (i, cell) in r.cells.iter().enumerate() {
            let Some((value, mask)) = cell else { continue };
            let at = start + i * w;
            let old = decode(bytes, at, mode).unwrap_or(0);
            let new = (old & !mask) | (value & mask);
            if new == old {
                continue;
            }
            mode.encode(new, &mut buf[..w]);
            p.cells += 1;
            match p.patches.last_mut() {
                Some(last) if last.offset + last.after.len() == at => {
                    last.before.extend_from_slice(&bytes[at..at + w]);
                    last.after.extend_from_slice(&buf[..w]);
                }
                _ => p.patches.push(Patch { offset: at, before: bytes[at..at + w].to_vec(), after: buf[..w].to_vec() }),
            }
        }
        if p.cells == before { counts.unchanged += 1 } else { counts.applicable += 1 }
    }
    p.label = format!("replace {} hit{}", counts.applicable, if counts.applicable == 1 { "" } else { "s" });
    (p, counts)
}

/// How many of the maps' cells an edit gives another value, and in how many of
/// the maps. A cell that two definitions share counts once.
pub fn changed_map_cells<'a>(p: &Proposal, maps: impl IntoIterator<Item = &'a MapDef>) -> (usize, usize) {
    let mut bytes: Vec<usize> = p
        .patches
        .iter()
        .flat_map(|patch| {
            let pairs = patch.before.iter().zip(&patch.after).enumerate();
            pairs.filter(|(_, (before, after))| before != after).map(|(i, _)| patch.offset + i)
        })
        .collect();
    bytes.sort_unstable();
    let changed = |r: Range<usize>| bytes.get(bytes.partition_point(|&at| at < r.start)).is_some_and(|&at| at < r.end);
    let mut cells = HashSet::new();
    let mut in_maps = 0;
    for map in maps {
        // Most maps are nowhere near the edit.
        if !changed(map.extent()) {
            continue;
        }
        let width = map.width();
        let mut any = false;
        for row in 0..map.rows as usize {
            for column in 0..map.columns as usize {
                let at = map.cell_offset(row, column);
                if changed(at..at + width) {
                    cells.insert(at);
                    any = true;
                }
            }
        }
        in_maps += usize::from(any);
    }
    (cells.len(), in_maps)
}

/// What a map search looks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MapField {
    #[default]
    Everywhere,
    Name,
    Symbol,
    Description,
    /// The text read as a hex address: maps whose values hold it, or whose
    /// start address contains those digits.
    Address,
}

/// Whether `map` matches `text` (case ignored) in `field`, and is of one of `shapes`.
/// Every space-separated word must match.
pub fn map_matches(map: &MapDef, text: &str, field: MapField, shapes: Shapes) -> bool {
    if !shapes.has(map.shape()) {
        return false;
    }
    let has = |hay: &str, w: &str| hay.to_lowercase().contains(w);
    let address = |w: &str| {
        let digits = w.strip_prefix("0x").or_else(|| w.strip_prefix('$')).unwrap_or(w);
        !digits.is_empty()
            && digits.chars().all(|c| c.is_ascii_hexdigit())
            && (format!("{:x}", map.address).contains(digits)
                || u64::from_str_radix(digits, 16).is_ok_and(|a| map.contains_cell_byte(a as usize)))
    };
    text.split_whitespace().all(|word| {
        let w = word.to_lowercase();
        match field {
            MapField::Name => has(&map.name, &w),
            MapField::Symbol => has(&map.symbol, &w),
            MapField::Description => has(&map.description, &w),
            MapField::Address => address(&w),
            MapField::Everywhere => {
                has(&map.name, &w) || has(&map.symbol, &w) || has(&map.description, &w) || has(&map.folder, &w) || address(&w)
            }
        }
    })
}

#[cfg(test)]
mod tests;
