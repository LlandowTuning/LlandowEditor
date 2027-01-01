//! The formula language of a map's conversion (`docs/LTDEF-FORMAT.md` 6.1), and
//! the [`Formula`] a map or axis carries.
//!
//! # The language
//!
//! ```text
//! expr    = term   { ("+" | "-") term }
//! term    = unary  { ("*" | "/") unary }
//! unary   = "-" unary | power
//! power   = atom [ "^" unary ]          (right-associative: 2^3^2 = 2^9)
//! atom    = number | variable | name "(" expr [ "," expr ] ")" | "(" expr ")"
//! number  = digits [ "." digits ] [ ("e" | "E") [ "+" | "-" ] digits ]   (also ".5" and "5.")
//! ```
//!
//! The variable is `x` (the stored number) in a formula that gives the shown
//! value, `y` (the shown value) in one that gives the stored number. The
//! functions are `abs sqrt exp ln log10 round floor ceil` (one argument) and
//! `min max pow` (two). `round` rounds halves away from zero. Nothing else
//! exists: no assignment, no other names, no strings, no implicit
//! multiplication. Unary minus binds looser than `^`, so `-2^2` is `-4`; an
//! exponent may carry its own sign, `2^-1` is `0.5`. Spaces, tabs and line
//! breaks between tokens are ignored.
//!
//! The text is untrusted (it comes out of files), so it is bounded: at most
//! [`MAX_LEN`] bytes and [`MAX_DEPTH`] levels of brackets, unary minuses and
//! exponents. [`Expr::parse`] never panics and [`Expr::eval`] recurses no
//! deeper than the tree, which those bounds keep small.
//!
//! Values are `f64`. An evaluation may give a result that is not finite (a
//! division by zero, the root of a negative number); that is the caller's error
//! for that cell, and nothing is ever written for it.

use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};

/// The longest formula accepted, in bytes.
pub const MAX_LEN: usize = 512;
/// The deepest nesting accepted (brackets, function arguments, unary minuses, exponents).
pub const MAX_DEPTH: usize = 32;

/// Which variable a formula is written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Var {
    /// The stored number, in a formula giving the shown value.
    X,
    /// The shown value, in a formula giving the stored number.
    Y,
}

impl Var {
    pub fn name(self) -> &'static str {
        match self {
            Var::X => "x",
            Var::Y => "y",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Bin {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum One {
    Abs,
    Sqrt,
    Exp,
    Ln,
    Log10,
    Round,
    Floor,
    Ceil,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Two {
    Min,
    Max,
    Pow,
}

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Num(f64),
    Var(usize),
    Neg(Box<Node>),
    Bin(Bin, Box<Node>, Box<Node>),
    One(One, Box<Node>),
    Two(Two, Box<Node>, Box<Node>),
}

impl Node {
    fn eval(&self, v: &[f64]) -> f64 {
        match self {
            Node::Num(n) => *n,
            Node::Var(i) => v[*i],
            Node::Neg(a) => -a.eval(v),
            Node::Bin(op, a, b) => {
                let (a, b) = (a.eval(v), b.eval(v));
                match op {
                    Bin::Add => a + b,
                    Bin::Sub => a - b,
                    Bin::Mul => a * b,
                    Bin::Div => a / b,
                    Bin::Pow => a.powf(b),
                }
            }
            Node::One(f, a) => {
                let a = a.eval(v);
                match f {
                    One::Abs => a.abs(),
                    One::Sqrt => a.sqrt(),
                    One::Exp => a.exp(),
                    One::Ln => a.ln(),
                    One::Log10 => a.log10(),
                    One::Round => a.round(),
                    One::Floor => a.floor(),
                    One::Ceil => a.ceil(),
                }
            }
            Node::Two(f, a, b) => {
                let (a, b) = (a.eval(v), b.eval(v));
                match f {
                    // Not `f64::min`, which would drop a NaN and hide the error.
                    Two::Min if a.is_nan() || b.is_nan() => f64::NAN,
                    Two::Max if a.is_nan() || b.is_nan() => f64::NAN,
                    Two::Min => a.min(b),
                    Two::Max => a.max(b),
                    Two::Pow => a.powf(b),
                }
            }
        }
    }
}

/// A parsed expression of one variable.
#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    root: Node,
}

struct Parser<'a> {
    src: &'a str,
    var: Var,
    cell_inputs: bool,
    pos: usize,
    depth: usize,
}

impl Parser<'_> {
    fn bytes(&self) -> &[u8] {
        self.src.as_bytes()
    }

    fn peek(&mut self) -> Option<u8> {
        while self.bytes().get(self.pos).is_some_and(|c| matches!(c, b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
        self.bytes().get(self.pos).copied()
    }

    /// Where we are, for a message: 1-based, in characters.
    fn at(&self) -> usize {
        self.src.get(..self.pos).map_or(self.pos, |s| s.chars().count()) + 1
    }

    fn fail<T>(&self, msg: impl std::fmt::Display) -> Result<T, String> {
        Err(format!("{msg} (character {})", self.at()))
    }

    fn here(&self) -> char {
        self.src.get(self.pos..).and_then(|s| s.chars().next()).unwrap_or('?')
    }

    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return self.fail(format!("nested more than {MAX_DEPTH} levels deep"));
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    fn expr(&mut self) -> Result<Node, String> {
        let mut left = self.term()?;
        loop {
            let op = match self.peek() {
                Some(b'+') => Bin::Add,
                Some(b'-') => Bin::Sub,
                _ => return Ok(left),
            };
            self.pos += 1;
            let right = self.term()?;
            left = Node::Bin(op, Box::new(left), Box::new(right));
        }
    }

    fn term(&mut self) -> Result<Node, String> {
        let mut left = self.unary()?;
        loop {
            let op = match self.peek() {
                Some(b'*') => Bin::Mul,
                Some(b'/') => Bin::Div,
                _ => return Ok(left),
            };
            self.pos += 1;
            let right = self.unary()?;
            left = Node::Bin(op, Box::new(left), Box::new(right));
        }
    }

    fn unary(&mut self) -> Result<Node, String> {
        if self.peek() == Some(b'-') {
            self.pos += 1;
            self.enter()?;
            let inner = self.unary()?;
            self.leave();
            return Ok(Node::Neg(Box::new(inner)));
        }
        self.power()
    }

    fn power(&mut self) -> Result<Node, String> {
        let base = self.atom()?;
        if self.peek() == Some(b'^') {
            self.pos += 1;
            self.enter()?;
            let exponent = self.unary()?;
            self.leave();
            return Ok(Node::Bin(Bin::Pow, Box::new(base), Box::new(exponent)));
        }
        Ok(base)
    }

    fn atom(&mut self) -> Result<Node, String> {
        match self.peek() {
            None => self.fail("the formula ends too soon"),
            Some(b'(') => {
                self.pos += 1;
                self.enter()?;
                let inner = self.expr()?;
                self.leave();
                self.close()?;
                Ok(inner)
            }
            Some(c) if c.is_ascii_digit() || c == b'.' => self.number(),
            Some(c) if c.is_ascii_alphabetic() || c == b'_' => self.name(),
            Some(_) => {
                let c = self.here();
                self.fail(format!("\"{c}\" is not understood: use numbers, {}, + - * / ^, brackets and functions", self.var.name()))
            }
        }
    }

    fn close(&mut self) -> Result<(), String> {
        if self.peek() == Some(b')') {
            self.pos += 1;
            Ok(())
        } else if self.peek().is_none() {
            self.fail("a bracket is not closed")
        } else {
            let c = self.here();
            self.fail(format!("\"{c}\" is not expected there; a bracket is not closed"))
        }
    }

    fn number(&mut self) -> Result<Node, String> {
        let start = self.pos;
        let digits = |p: &mut Self| {
            let from = p.pos;
            while p.bytes().get(p.pos).is_some_and(u8::is_ascii_digit) {
                p.pos += 1;
            }
            p.pos - from
        };
        let mut n = digits(self);
        if self.bytes().get(self.pos) == Some(&b'.') {
            self.pos += 1;
            n += digits(self);
        }
        if n == 0 {
            return self.fail("a number needs digits");
        }
        if matches!(self.bytes().get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.bytes().get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if digits(self) == 0 {
                return self.fail("an exponent needs digits");
            }
        }
        let text = &self.src[start..self.pos];
        match text.parse::<f64>() {
            Ok(v) if v.is_finite() => Ok(Node::Num(v)),
            Ok(_) => self.fail(format!("{text} is too large")),
            Err(_) => self.fail(format!("\"{text}\" is not a number")),
        }
    }

    fn name(&mut self) -> Result<Node, String> {
        let start = self.pos;
        while self.bytes().get(self.pos).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
            self.pos += 1;
        }
        let name = &self.src[start..self.pos];
        if self.peek() == Some(b'(') {
            self.pos += 1;
            return self.call(name);
        }
        if self.cell_inputs {
            return match ["x", "y", "row", "col", "current", "original", "original_x", "original_y"]
                .iter()
                .position(|input| name.eq_ignore_ascii_case(input))
            {
                Some(i) => Ok(Node::Var(i)),
                None => self.fail(format!("Unknown input {name}. Use X, Y, row, col, current, original, original_x or original_y.")),
            };
        }
        if name == self.var.name() {
            return Ok(Node::Var(0));
        }
        match name {
            "x" | "y" => self.fail(format!("this formula is written in {}, not {name}", self.var.name())),
            _ => self.fail(format!("\"{name}\" is not known: the only name is {} (and the functions abs, min, max, sqrt, exp, ln, log10, pow, round, floor, ceil)", self.var.name())),
        }
    }

    fn call(&mut self, name: &str) -> Result<Node, String> {
        let arity = match name {
            "abs" | "sqrt" | "exp" | "ln" | "log10" | "round" | "floor" | "ceil" => 1,
            "min" | "max" | "pow" => 2,
            _ => return self.fail(format!("\"{name}\" is not a function (abs, min, max, sqrt, exp, ln, log10, pow, round, floor, ceil)")),
        };
        self.enter()?;
        let mut args = vec![self.expr()?];
        while self.peek() == Some(b',') {
            self.pos += 1;
            args.push(self.expr()?);
        }
        self.leave();
        self.close()?;
        if args.len() != arity {
            return self.fail(format!("{name} takes {arity} argument{}, not {}", if arity == 1 { "" } else { "s" }, args.len()));
        }
        let mut args = args.into_iter();
        let a = Box::new(args.next().expect("one argument"));
        Ok(match name {
            "abs" => Node::One(One::Abs, a),
            "sqrt" => Node::One(One::Sqrt, a),
            "exp" => Node::One(One::Exp, a),
            "ln" => Node::One(One::Ln, a),
            "log10" => Node::One(One::Log10, a),
            "round" => Node::One(One::Round, a),
            "floor" => Node::One(One::Floor, a),
            "ceil" => Node::One(One::Ceil, a),
            _ => {
                let b = Box::new(args.next().expect("two arguments"));
                Node::Two(
                    match name {
                        "min" => Two::Min,
                        "max" => Two::Max,
                        _ => Two::Pow,
                    },
                    a,
                    b,
                )
            }
        })
    }
}

/// A separate entry point keeps cell variables out of single-value conversions.
pub(crate) struct CellExpression(Expr);

impl CellExpression {
    pub(crate) fn parse(source: &str) -> Result<Self, String> {
        Expr::parse_inputs(&typed(source), Var::X, true).map(Self)
    }

    pub(crate) fn eval(&self, inputs: &[f64; 8]) -> f64 {
        self.0.root.eval(inputs)
    }
}

impl Expr {
    /// Parse `src`, a formula of `var`. The text is checked whole: nothing may
    /// follow the expression.
    pub fn parse(src: &str, var: Var) -> Result<Expr, String> {
        Self::parse_inputs(src, var, false)
    }

    fn parse_inputs(src: &str, var: Var, cell_inputs: bool) -> Result<Expr, String> {
        if src.len() > MAX_LEN {
            return Err(format!("the formula is {} bytes long; the most allowed is {MAX_LEN}", src.len()));
        }
        let mut p = Parser { src, var, cell_inputs, pos: 0, depth: 0 };
        if p.peek().is_none() {
            return Err(format!("type a formula of {}", var.name()));
        }
        let root = p.expr()?;
        if p.peek().is_some() {
            let c = p.here();
            return p.fail(format!("\"{c}\" is not expected there"));
        }
        Ok(Expr { root })
    }

    /// Prove a line or reciprocal from the operators. Only combine a variable
    /// expression with constants. In particular, never discard a function,
    /// cancel a denominator or infer global behaviour from sample points.
    pub(crate) fn scaling(&self) -> Option<crate::maps::Scaling> {
        use crate::maps::Scaling;

        fn reduce(node: &Node) -> Option<Scaling> {
            let line = |factor, offset| Scaling { factor, offset, pre_offset: 0.0, reciprocal: false };
            let scale = |s: Scaling, k: f64| Scaling { factor: s.factor * k, offset: s.offset * k, ..s };
            let s = match node {
                Node::Num(n) => line(0.0, *n),
                Node::Var(_) => line(1.0, 0.0),
                Node::Neg(a) => scale(reduce(a)?, -1.0),
                Node::Bin(op, a, b) => {
                    let (a, b) = (reduce(a)?, reduce(b)?);
                    // A zero slope represents a constant. Preserve expressions with
                    // two variable operands, even if they happen to cancel.
                    let result = match op {
                        Bin::Add if b.factor == 0.0 => Scaling { offset: a.offset + b.offset, ..a },
                        Bin::Add if a.factor == 0.0 => Scaling { offset: a.offset + b.offset, ..b },
                        Bin::Sub if b.factor == 0.0 => Scaling { offset: a.offset - b.offset, ..a },
                        Bin::Sub if a.factor == 0.0 => Scaling { factor: -b.factor, offset: a.offset - b.offset, ..b },
                        Bin::Mul if b.factor == 0.0 => scale(a, b.offset),
                        Bin::Mul if a.factor == 0.0 => scale(b, a.offset),
                        Bin::Div if b.factor == 0.0 && b.offset != 0.0 => {
                            Scaling { factor: a.factor / b.offset, offset: a.offset / b.offset, ..a }
                        }
                        Bin::Div if a.factor == 0.0 && !b.reciprocal && b.factor != 0.0 => {
                            Scaling { factor: a.offset / b.factor, offset: 0.0, pre_offset: b.offset / b.factor, reciprocal: true }
                        }
                        _ => return None,
                    };
                    // Never turn a vanishing slope into a literal constant, e.g.
                    // 0 / (x - 1) still has a pole at 1.
                    if result.factor == 0.0 && (a.factor != 0.0 || b.factor != 0.0) {
                        return None;
                    }
                    result
                }
                Node::One(..) | Node::Two(..) => return None,
            };
            (s.factor.is_finite() && s.offset.is_finite() && s.pre_offset.is_finite()).then_some(s)
        }

        reduce(&self.root)
    }

    /// The value at `v`. Not finite where the formula has no number there.
    pub fn eval(&self, v: f64) -> f64 {
        self.root.eval(&[v])
    }
}

/// A typed formula as the language reads it: the multiplication, division and
/// minus signs of a text editor or a spreadsheet are their ASCII forms.
pub fn typed(text: &str) -> String {
    text.replace('×', "*").replace('÷', "/").replace(['−', '–'], "-")
}

// --- the stored numbers a formula works over ------------------------------------

/// The stored numbers a map's cell (or an axis's breakpoint) can hold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Domain {
    /// Whole numbers from `lo` to `hi`, both held.
    Int { lo: i64, hi: i64 },
    /// Every finite 32-bit float.
    F32,
}

/// Whether, and how, a map with this formula can be edited.
#[derive(Clone, Debug, PartialEq)]
pub enum Editing {
    /// `toStored` is given: a typed value goes through it.
    Inverse,
    /// `toShown` rises (or falls) steadily over the whole storage range: the
    /// stored number that shows a typed value is found by search.
    Search { rising: bool },
    /// No way back from a shown value to a stored number; the reason is a sentence.
    ReadOnly(String),
}

impl Editing {
    /// A short phrase for a dialog.
    pub fn label(&self) -> String {
        match self {
            Editing::Inverse => "editable: the \"to stored\" formula turns a typed value into the stored number".into(),
            Editing::Search { rising: true } => "editable: the stored number is found by search (the formula rises steadily)".into(),
            Editing::Search { rising: false } => "editable: the stored number is found by search (the formula falls steadily)".into(),
            Editing::ReadOnly(why) => format!("read-only: {why}"),
        }
    }

    pub fn is_editable(&self) -> bool {
        !matches!(self, Editing::ReadOnly(_))
    }
}

/// Points of the storage range tried when deciding whether a formula is
/// steady, beyond the ends. A domain of at most [`EXACT_UP_TO`] numbers is
/// tried in full.
const SAMPLES: i64 = 4096;
const EXACT_UP_TO: i64 = 70_000;

/// The key a float's bits sort by (the IEEE total order), and back.
fn key_of(f: f32) -> i64 {
    let bits = f.to_bits();
    i64::from(bits ^ ((((bits as i32) >> 31) as u32) | 0x8000_0000))
}

fn from_key(key: i64) -> f32 {
    let key = key as u32;
    f32::from_bits(key ^ ((!(((key as i32) >> 31) as u32)) | 0x8000_0000))
}

impl Domain {
    /// The numbers in order, by index: `at(lo)` is the first and `at(hi)` the last.
    fn bounds(self) -> (i64, i64) {
        match self {
            Domain::Int { lo, hi } => (lo, hi),
            Domain::F32 => (key_of(-f32::MAX), key_of(f32::MAX)),
        }
    }

    fn at(self, index: i64) -> f64 {
        match self {
            Domain::Int { .. } => index as f64,
            Domain::F32 => f64::from(from_key(index)),
        }
    }

    /// The indexes to try for steadiness: all of a small domain, otherwise an
    /// even spread, both ends, and the places formulas turn (around 0, and for
    /// floats the powers of ten).
    fn sample(self) -> Vec<i64> {
        let (lo, hi) = self.bounds();
        if hi - lo < EXACT_UP_TO {
            return (lo..=hi).collect();
        }
        let mut v: Vec<i64> = (0..=SAMPLES)
            .map(|k| (i128::from(lo) + (i128::from(hi) - i128::from(lo)) * i128::from(k) / i128::from(SAMPLES)) as i64)
            .collect();
        v.extend((0..64).flat_map(|k| [lo + k, hi - k]));
        match self {
            Domain::Int { .. } => {
                if lo <= 0 && 0 <= hi {
                    v.extend((-64..=64).filter(|k| (lo..=hi).contains(k)));
                }
            }
            Domain::F32 => {
                let mut fs = vec![0.0f32, f32::MIN_POSITIVE, -f32::MIN_POSITIVE];
                for e in -38..=38 {
                    let m = 10f32.powi(e);
                    fs.extend([m, -m]);
                }
                v.extend(fs.into_iter().map(key_of));
                // -0.0 is the same number as 0.0; not a second point.
                v.retain(|&k| k != key_of(-0.0));
            }
        }
        v.sort_unstable();
        v.dedup();
        v
    }
}

struct Compiled {
    shown: Result<Expr, String>,
    stored: Option<Result<Expr, String>>,
    editing: Mutex<Vec<(Domain, Editing)>>,
}

/// A conversion that is not `stored × factor + offset`: a formula of the stored
/// number for the shown value, and optionally one back.
///
/// The text is kept as written (it is what the file holds); it is parsed once,
/// on first use. A `Formula` does not change after it is made, so what was
/// parsed is always what the text says.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Formula {
    to_shown: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to_stored: Option<String>,
    #[serde(skip)]
    compiled: OnceLock<Arc<Compiled>>,
}

impl std::fmt::Debug for Compiled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Compiled")
    }
}

impl PartialEq for Formula {
    fn eq(&self, other: &Self) -> bool {
        self.to_shown == other.to_shown && self.to_stored == other.to_stored
    }
}

impl Formula {
    pub fn new(to_shown: impl Into<String>, to_stored: Option<String>) -> Formula {
        Formula { to_shown: to_shown.into(), to_stored, compiled: OnceLock::new() }
    }

    /// The text of the formula giving the shown value (of `x`).
    pub fn to_shown(&self) -> &str {
        &self.to_shown
    }

    /// The text of the formula giving the stored number (of `y`), if there is one.
    pub fn to_stored(&self) -> Option<&str> {
        self.to_stored.as_deref()
    }

    fn compiled(&self) -> &Compiled {
        self.compiled.get_or_init(|| {
            Arc::new(Compiled {
                shown: Expr::parse(&self.to_shown, Var::X).map_err(|e| format!("the formula for the shown value: {e}")),
                stored: self
                    .to_stored
                    .as_deref()
                    .map(|t| Expr::parse(t, Var::Y).map_err(|e| format!("the formula for the stored number: {e}"))),
                editing: Mutex::new(Vec::new()),
            })
        })
    }

    /// Whether both formulas read.
    pub fn check(&self) -> Result<(), String> {
        let c = self.compiled();
        c.shown.as_ref().map_err(Clone::clone)?;
        if let Some(Err(e)) = &c.stored {
            return Err(e.clone());
        }
        Ok(())
    }

    /// The shown value of stored number `x`; NaN where the formula has no
    /// finite number (or does not read).
    pub fn shown(&self, x: f64) -> f64 {
        match &self.compiled().shown {
            Ok(e) => {
                let v = e.eval(x);
                if v.is_finite() { v } else { f64::NAN }
            }
            Err(_) => f64::NAN,
        }
    }

    fn inverse(&self, y: f64) -> Option<f64> {
        match self.compiled().stored.as_ref()? {
            Ok(e) => Some(e.eval(y)),
            Err(_) => Some(f64::NAN),
        }
    }

    /// How a map or axis storing `domain` can be edited. Decided once for each
    /// domain, then remembered.
    pub fn editing(&self, domain: Domain) -> Editing {
        let c = self.compiled();
        if let Err(e) = self.check() {
            return Editing::ReadOnly(e);
        }
        if c.stored.is_some() {
            return Editing::Inverse;
        }
        let mut seen = c.editing.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((_, e)) = seen.iter().find(|(d, _)| *d == domain) {
            return e.clone();
        }
        let e = self.steady(domain);
        seen.push((domain, e.clone()));
        e
    }

    /// Whether the shown value rises, or falls, at every one of the points tried.
    fn steady(&self, domain: Domain) -> Editing {
        let (lo, hi) = domain.bounds();
        if hi <= lo {
            return Editing::Search { rising: true };
        }
        // Whole numbers must each show a different value, or two stored numbers
        // would be one shown value. Floats are only asked not to turn back: near
        // zero, many floats share one double.
        let strict = matches!(domain, Domain::Int { .. });
        let mut last: Option<f64> = None;
        let mut rising: Option<bool> = None;
        for i in domain.sample() {
            let x = domain.at(i);
            let v = self.shown(x);
            if !v.is_finite() {
                return Editing::ReadOnly(format!(
                    "the formula has no number at the stored value {x}, and no \"to stored\" formula was given"
                ));
            }
            if let Some(prev) = last {
                if v == prev && strict || rising.is_some_and(|r| if r { v < prev } else { v > prev }) {
                    return Editing::ReadOnly(format!(
                        "the formula does not rise or fall steadily over the stored range (it breaks at {x}), and no \"to stored\" formula was given"
                    ));
                }
                if v != prev {
                    rising = Some(v > prev);
                }
            }
            last = Some(v);
        }
        if rising.is_none() {
            return Editing::ReadOnly(
                "the formula gives the same value for every stored number, and no \"to stored\" formula was given".into(),
            );
        }
        Editing::Search { rising: rising.unwrap_or(true) }
    }

    /// The stored number (before rounding to what the cell holds) that shows as
    /// `y`, and whether `y` is out of reach (the nearest end of the range is
    /// then given). With a "to stored" formula it is that formula's result; an
    /// error where it is not finite. Without, the number is found by search on
    /// the stored numbers.
    pub fn stored_for(&self, y: f64, domain: Domain) -> Result<(f64, bool), String> {
        if !y.is_finite() {
            return Err("a value is not a number".into());
        }
        match self.editing(domain) {
            Editing::ReadOnly(why) => Err(why),
            Editing::Inverse => match self.inverse(y) {
                Some(n) if n.is_finite() => Ok((n, false)),
                _ => Err(format!("the formula for the stored number gives no number for {y}")),
            },
            Editing::Search { rising } => {
                let (lo, hi) = domain.bounds();
                let f = |i: i64| self.shown(domain.at(i));
                // The first index whose value has reached `y`.
                let reached = |v: f64| if rising { v >= y } else { v <= y };
                let (flo, fhi) = (f(lo), f(hi));
                if reached(flo) {
                    return Ok((domain.at(lo), flo != y));
                }
                if !reached(fhi) {
                    return Ok((domain.at(hi), fhi != y));
                }
                let (mut a, mut b) = (lo, hi);
                while b - a > 1 {
                    let mid = a + (b - a) / 2;
                    if reached(f(mid)) { b = mid } else { a = mid }
                }
                let (da, db) = ((f(a) - y).abs(), (f(b) - y).abs());
                let pick = if da < db || (da == db && a % 2 == 0) { a } else { b };
                Ok((domain.at(pick), false))
            }
        }
    }

    /// The straight line `stored × factor + offset` nearest this formula over
    /// the stored range (least squares over 65 evenly spread numbers; for
    /// floats, over -1000 to 1000), for readers that have no formulas.
    /// `None` where there is no such line (the formula gives no numbers).
    pub fn linear_fit(&self, domain: Domain) -> Option<(f64, f64)> {
        let (lo, hi) = match domain {
            Domain::Int { lo, hi } => (lo as f64, hi as f64),
            Domain::F32 => (-1000.0, 1000.0),
        };
        let points: Vec<(f64, f64)> = (0..=64)
            .map(|k| lo + (hi - lo) * f64::from(k) / 64.0)
            .map(|x| if matches!(domain, Domain::Int { .. }) { x.round_ties_even() } else { x })
            .map(|x| (x, self.shown(x)))
            .filter(|(_, y)| y.is_finite())
            .collect();
        if points.len() < 2 {
            return None;
        }
        let n = points.len() as f64;
        let (mx, my) = (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
        let sxx: f64 = points.iter().map(|p| (p.0 - mx) * (p.0 - mx)).sum();
        let sxy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
        if sxx == 0.0 {
            return None;
        }
        let factor = sxy / sxx;
        let offset = my - factor * mx;
        (factor.is_finite() && offset.is_finite() && factor != 0.0).then(|| (crate::maps::tidy(factor), crate::maps::tidy(offset)))
    }
}

#[cfg(test)]
mod tests;
