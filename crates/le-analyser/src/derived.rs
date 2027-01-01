//! Saved, source-bound arithmetic. Derived traces never enter the LTN recorder.
//! Evaluate at input changes and explicitly terminate each result at the first
//! input expiry. Inputs may arrive independently or out of order across sources.
mod setup;
mod units;
use super::*;
use crate::layouts::Trace;

const SOURCE: &str = "Calculated · saved";
const MAX_INPUTS: usize = 8;
const UNVERIFIED: &str = "Calculated · unverified";

/// Fingerprint immutable input data only. Opening a saved calculation or
/// changing a filename must not change the identity of the recording.
pub(crate) fn recording_key(log: &Log) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"le-analyser/recording/v1");
    // Marks are mutable annotations. A new mark must not detach a stored
    // setup from its input. Hash raw doubles directly, including signed zero.
    serde_json::to_writer(&mut hash, &(log.start_utc, &log.gaps, log.dropped)).expect("in-memory recording header");
    let mut buffer = Vec::with_capacity(65536);
    for ch in log.channels.iter().filter(|c| measured(c)) {
        let meta = (&ch.source, &ch.id, &ch.name, &ch.unit, ch.priority, ch.rate_hz, &ch.states, ch.samples.len());
        serde_json::to_writer(&mut hash, &meta).expect("in-memory channel identity");
        for sample in &ch.samples {
            buffer.extend_from_slice(&sample.t.to_le_bytes());
            buffer.push(match sample.quality {
                Quality::Good => 0,
                Quality::Unavailable => 1,
                Quality::Error => 2,
            });
            buffer.push(u8::from(sample.value.is_some()) | (u8::from(sample.raw.is_some()) << 1) | (u8::from(sample.text.is_some()) << 2));
            if let Some(v) = sample.value {
                buffer.extend_from_slice(&v.to_le_bytes());
            }
            if let Some(v) = sample.raw {
                buffer.extend_from_slice(&v.to_le_bytes());
            }
            if let Some(text) = &sample.text {
                buffer.extend_from_slice(&(text.len() as u64).to_le_bytes());
                buffer.extend_from_slice(text.as_bytes());
            }
            if buffer.len() >= 65536 {
                hash.update(&buffer);
                buffer.clear();
            }
        }
        hash.update(&buffer);
        buffer.clear();
    }
    format!("{:x}", hash.finalize())
}

fn measured(ch: &Channel) -> bool {
    ch.source != SOURCE && ch.source != "Calculated" && !unverified(ch)
}

pub(crate) fn unverified(ch: &Channel) -> bool {
    ch.source == UNVERIFIED
}

#[derive(Clone, Serialize, Deserialize)]
struct Input {
    trace: Trace,
    unit: String,
}

impl Input {
    fn from(c: &Channel) -> Self {
        Self { trace: Trace::from(c), unit: c.unit.clone() }
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Recipe {
    inputs: Vec<Input>,
    #[serde(default)]
    parameters: Vec<setup::Parameter>,
    expression: String,
    unit: String,
    #[serde(default)]
    reviewed: bool,
    #[serde(default)]
    checked_units: bool,
}

/// A small bounded arithmetic grammar. Only A–H, finite decimal literals,
/// parentheses, unary minus and the four binary operations are supported.
#[derive(PartialEq)]
enum Expr {
    Input(usize),
    Constant(f64),
    Neg(Box<Self>),
    Binary(u8, Box<Self>, Box<Self>),
}

impl Expr {
    fn parse(text: &str, n: usize) -> Result<Self, &'static str> {
        if !(1..=MAX_INPUTS).contains(&n) || text.len() > 192 || !text.is_ascii() {
            return Err("Use 1–8 inputs and up to 192 ASCII characters.");
        }
        fn take(s: &mut &str, op: char) -> bool {
            *s = s.trim_start();
            if let Some(rest) = s.strip_prefix(op) {
                *s = rest;
                true
            } else {
                false
            }
        }
        fn read(s: &mut &str, precedence: u8, used: &mut u16, depth: u8) -> Option<Expr> {
            if depth > 24 {
                return None;
            }
            let mut lhs = if take(s, '(') {
                let v = read(s, 0, used, depth + 1)?;
                if !take(s, ')') {
                    return None;
                }
                v
            } else if take(s, '-') {
                Expr::Neg(Box::new(read(s, 3, used, depth + 1)?))
            } else if let Some(&v @ b'A'..=b'H') = s.as_bytes().first() {
                *s = &s[1..];
                *used |= 1 << (v - b'A');
                Expr::Input((v - b'A') as usize)
            } else {
                let len = s.bytes().take_while(|c| c.is_ascii_digit() || *c == b'.').count();
                let number = s[..len].parse::<f64>().ok().filter(|v| v.is_finite())?;
                *s = &s[len..];
                Expr::Constant(number)
            };
            loop {
                *s = s.trim_start();
                let Some(&op) = s.as_bytes().first() else { break };
                let strength = match op {
                    b'+' | b'-' => 1,
                    b'*' | b'/' => 2,
                    _ => break,
                };
                if strength < precedence {
                    break;
                }
                *s = &s[1..];
                lhs = Expr::Binary(op, Box::new(lhs), Box::new(read(s, strength + 1, used, depth + 1)?));
            }
            Some(lhs)
        }
        let mut used = 0;
        let mut rest = text;
        let result = read(&mut rest, 0, &mut used, 0).filter(|_| rest.is_empty()).ok_or("Check the expression and parentheses.")?;
        if used != (1 << n) - 1 {
            return Err("Use every selected input and remove any extra variables.");
        }
        Ok(result)
    }

    fn eval(&self, x: &[f64; MAX_INPUTS]) -> Option<f64> {
        let v = match self {
            Self::Input(i) => x[*i],
            Self::Constant(v) => *v,
            Self::Neg(a) => -a.eval(x)?,
            Self::Binary(op, a, b) => {
                let (a, b) = (a.eval(x)?, b.eval(x)?);
                match op {
                    b'+' => a + b,
                    b'-' => a - b,
                    b'*' => a * b,
                    b'/' if b != 0. => a / b,
                    _ => return None,
                }
            }
        };
        v.is_finite().then_some(v)
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
struct Binding {
    index: usize,
    mul: f64,
    add: f64,
}

impl Recipe {
    fn resolve(&self, log: &Log) -> Result<Vec<Binding>, String> {
        self.inputs
            .iter()
            .map(|input| {
                let mut choices = log.channels.iter().enumerate().filter(|(_, c)| measured(c) && input.trace.matches(c));
                let Some((index, ch)) = choices.next() else {
                    return Err(format!("Missing input · {}", input.trace.label()));
                };
                if choices.next().is_some() {
                    return Err(format!("Ambiguous input · {}", input.trace.label()));
                }
                let (mul, add) =
                    conversion(&ch.unit, &input.unit).ok_or_else(|| format!("Check conversion of {} to {}", ch.unit, input.unit))?;
                Ok(Binding { index, mul, add })
            })
            .collect()
    }
}

/// Remember each input's tail, including count so equal-time observations and
/// a rolling trim are both detected. Recompute only the affected time suffix.
struct Active {
    recipe: Recipe,
    tree: Expr,
    output: usize,
    tails: Vec<(Binding, usize, f64, f64)>,
    expires: Option<f64>,
    problem: Option<String>,
}

impl Active {
    fn update(&mut self, log: &mut Log, now: f64, required: &mut HashSet<String>) -> bool {
        let bindings = match self.recipe.resolve(log) {
            Ok(v) => v,
            Err(e) => {
                self.problem = Some(e);
                self.tails.clear();
                self.expires = None;
                return !std::mem::take(&mut log.channels[self.output].samples).is_empty();
            }
        };
        self.problem = None;
        let mut start = f64::INFINITY;
        let mut tails = vec![];
        for (i, &binding) in bindings.iter().enumerate() {
            let ch = &log.channels[binding.index];
            required.insert(ch.key());
            let count = ch.samples.len();
            let last = ch.samples.last().map_or(f64::NEG_INFINITY, |s| s.t);
            let age = ch.max_age();
            match self.tails.get(i).copied() {
                Some((b, len, t, ttl)) if b == binding && ttl == age && len <= count && (len == 0 || ch.samples[len - 1].t == t) => {
                    if count > len {
                        start = start.min(ch.samples[len].t);
                    }
                }
                _ => start = f64::NEG_INFINITY,
            }
            tails.push((binding, count, last, age));
        }
        self.tails = tails;
        let horizon = self.tails.iter().map(|(_, _, last, _)| *last).fold(now, f64::max);
        if let Some(expiry) = self.expires
            && expiry <= horizon
        {
            start = start.min(expiry);
        }
        if start == f64::INFINITY {
            return false;
        }
        let mut times = Vec::new();
        if self.expires == Some(start) {
            times.push(start);
        }
        for b in &bindings {
            let samples = &log.channels[b.index].samples;
            let first = samples.partition_point(|s| s.t < start);
            times.extend(samples[first..].iter().map(|s| s.t));
        }
        times.sort_unstable_by(f64::total_cmp);
        times.dedup();
        let mut output = std::mem::take(&mut log.channels[self.output].samples);
        output.truncate(output.partition_point(|s| s.t < start));
        let mut values = [0.; MAX_INPUTS];
        self.expires = None;
        for t in times {
            if let Some(expiry) = self.expires.take().filter(|&v| v < t) {
                output.push(missing(expiry));
            }
            let mut expiry = f64::INFINITY;
            let mut valid = true;
            for (i, b) in bindings.iter().enumerate() {
                let ch = &log.channels[b.index];
                let Some(sample) = ch.sample_at(t, &log.gaps) else {
                    valid = false;
                    break;
                };
                let Some(v) = sample.number() else {
                    valid = false;
                    break;
                };
                values[i] = v * b.mul + b.add;
                expiry = expiry.min((sample.t + ch.max_age()).next_up());
            }
            match self.tree.eval(&values).filter(|_| valid) {
                Some(v) => {
                    output.push(numeric(t, v));
                    self.expires = Some(expiry);
                }
                None => output.push(missing(t)),
            }
        }
        if let Some(expiry) = self.expires.filter(|&v| v <= horizon) {
            output.push(missing(expiry));
            self.expires = None;
        }
        log.channels[self.output].samples = output;
        true
    }
}

fn missing(t: f64) -> Sample {
    Sample { t, quality: Quality::Unavailable, ..Default::default() }
}

#[derive(Default)]
pub struct Panel {
    setup: Setup,
    form: setup::Form,
    quick_setups: HashSet<usize>,
    active: HashMap<String, Active>,
    name: String,
    draft: Recipe,
    message: String,
}

#[derive(Default, Clone, Serialize, Deserialize, PartialEq)]
pub(super) struct Setup {
    version: String,
    values: std::collections::BTreeMap<String, (f64, String)>,
}

impl Panel {
    pub(crate) fn track_quick(&mut self, index: usize, inputs: [usize; 2]) {
        if inputs
            .iter()
            .any(|i| self.quick_setups.contains(i) || self.active.values().any(|v| v.output == *i && !v.recipe.parameters.is_empty()))
        {
            self.quick_setups.insert(index);
        }
    }
    pub(crate) fn review_setup(&self) -> String {
        if self.setup == Setup::default() { String::new() } else { serde_json::to_string(&self.setup).expect("In-memory setup") }
    }

    pub fn update(&mut self, log: &mut Log, now: f64, required: &mut HashSet<String>) -> bool {
        let mut changed = false;
        for a in self.active.values_mut() {
            changed |= a.update(log, now, required);
        }
        changed
    }

    fn activate(&mut self, name: &str, recipe: &Recipe, log: &mut Log) -> Result<usize, String> {
        if let Some(a) = self.active.get(name) {
            return Ok(a.output);
        }
        if recipe.unit.trim().is_empty() || name.trim().is_empty() {
            return Err("Name the calculation and give the output unit.".into());
        }
        let (tree, verified) = recipe.bind_setup(&self.setup)?;
        // Never silently reinterpret a previously saved expression whose
        // author supplied conversion factors in the arithmetic itself.
        if !recipe.checked_units && recipe.parameters.is_empty() && tree != Expr::parse(&recipe.expression, recipe.inputs.len())? {
            return Err(format!("{name} predates automatic unit conversion. Review with Edit copy before use."));
        }
        recipe.resolve(log)?;
        if log.channels.iter().any(|c| !measured(c) && c.id == name) {
            return Err("A channel with that identity already exists.".into());
        }
        let output = log.channels.len();
        let now = log.duration();
        log.channels.push(Channel {
            source: if verified || recipe.reviewed { SOURCE } else { UNVERIFIED }.into(),
            id: name.into(),
            name: name.into(),
            unit: recipe.unit.clone(),
            // Freshness is bounded explicitly by the earliest input expiry.
            rate_hz: Some(0.2),
            ..Default::default()
        });
        let mut active = Active { recipe: recipe.clone(), tree, output, tails: vec![], expires: None, problem: None };
        active.update(log, now, &mut HashSet::new());
        self.active.insert(name.into(), active);
        Ok(output)
    }

    pub fn restore(&mut self, ids: &[Trace], prefs: &Preferences, log: &mut Log) {
        for trace in ids {
            let Trace { source, id, unit } = trace;
            if (source == SOURCE || source == UNVERIFIED)
                && let Some(r) = prefs.calculations.get(id)
                && r.unit == *unit
                && let Err(problem) = self.activate(id, r, log)
            {
                self.message = problem;
            }
        }
    }
}

impl App {
    pub fn saved_calculations(&mut self, ui: &mut egui::Ui) {
        self.run_setup(ui);
        let mut use_saved = None;
        let panel = &mut self.derived;
        ui.strong("Saved calculations · recordings and live data");
        for (name, r) in &self.prefs.calculations {
            ui.horizontal_wrapped(|ui| {
                if ui.button(format!("Use {name}")).clicked() {
                    use_saved = Some(name.clone());
                }
                if ui.small_button("Edit copy").clicked() {
                    panel.draft = r.clone();
                    panel.draft.reviewed = false;
                    panel.name = format!("{name} copy");
                }
                ui.label(format!("{} [{}]", r.expression, r.unit));
                if let Some(active) = panel.active.get(name) {
                    let value = &self.log.channels[active.output];
                    if unverified(value) {
                        ui.colored_label(ui::warning(), "Unverified units · view only. Review in Edit copy.");
                    }
                    if let Some(reason) = &active.problem {
                        ui.colored_label(ui::warning(), reason);
                    } else if value.at(self.cursor, &self.log.gaps).is_none() {
                        ui.weak("Unavailable at cursor");
                    }
                }
            });
        }
        ui.collapsing("New saved calculation", |ui| {
            let r = &mut panel.draft;
            let before = serde_json::to_vec(r).ok();
            ui.horizontal(|ui| {
                let title = ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut panel.name).desired_width(160.)).labelled_by(title.id);
                let title = ui.label("Output unit");
                ui.add(egui::TextEdit::singleline(&mut r.unit).desired_width(70.)).labelled_by(title.id);
            });
            ui.weak("Use A–H, decimals, + - * / and parentheses. Units convert automatically. A/B in % includes ×100.");
            let mut remove = None;
            for (i, input) in r.inputs.iter_mut().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    let title = ui.label(char::from(b'A' + i as u8).to_string());
                    egui::ComboBox::from_id_salt(("derived-input", i))
                        .width(225.)
                        .selected_text(input.trace.label())
                        .show_ui(ui, |ui| {
                            for c in self.log.channels.iter().filter(|c| measured(c)) {
                                let text = format!("{} · {}", c.name, Trace::from(c).label());
                                if ui.selectable_label(input.trace.matches(c), text).clicked() {
                                    *input = Input::from(c);
                                }
                            }
                        })
                        .response
                        .labelled_by(title.id);
                    let unit = ui.label("Use as");
                    ui.add(egui::TextEdit::singleline(&mut input.unit).desired_width(70.)).labelled_by(unit.id);
                    if ui.small_button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                r.inputs.remove(i);
            }
            if ui.add_enabled(r.inputs.len() + r.parameters.len() < MAX_INPUTS, egui::Button::new("Add input")).clicked()
                && let Some(c) = self
                    .log
                    .channels
                    .iter()
                    .filter(|c| measured(c))
                    .find(|c| !r.inputs.iter().any(|input| input.trace.matches(c)))
                    .or_else(|| self.log.channels.first())
            {
                r.inputs.push(Input::from(c));
            }
            r.parameters_ui(ui, &panel.setup);
            ui.horizontal(|ui| {
                let title = ui.label("Expression");
                ui.add(egui::TextEdit::singleline(&mut r.expression).hint_text("(A + B) / 2 - C")).labelled_by(title.id);
            });
            if before != serde_json::to_vec(r).ok() {
                r.reviewed = false;
            }
            if !r.inputs.is_empty() && !r.expression.is_empty() {
                match r.bind_setup(&panel.setup) {
                    Err(reason) => {
                        ui.colored_label(ui::warning(), reason);
                    }
                    Ok((_, true)) => {
                        ui.weak(format!("Verified output · {}", r.unit));
                    }
                    Ok((_, false)) => {
                        ui.colored_label(ui::warning(), "Custom quantity · view only until reviewed. Check the input units.");
                        ui.checkbox(&mut r.reviewed, "I verified this expression and its custom output unit for measurement review");
                    }
                }
            }
            ui.horizontal(|ui| {
                if ui.button("Save and use").clicked() {
                    let name = panel.name.trim();
                    let save = || -> Result<(), String> {
                        if name.is_empty() || r.unit.trim().is_empty() {
                            return Err("Enter a name and output unit.".into());
                        }
                        if self.prefs.calculations.contains_key(name) {
                            return Err("Choose a new name to preserve existing layouts.".into());
                        }
                        r.bind_setup(&panel.setup)?;
                        r.resolve(&self.log)?;
                        Ok(())
                    };
                    match save() {
                        Err(reason) => panel.message = reason,
                        Ok(()) => {
                            r.checked_units = true;
                            self.prefs.calculations.insert(name.into(), r.clone());
                            match self.prefs.save() {
                                Err(reason) => {
                                    self.prefs.calculations.remove(name);
                                    panel.message = reason;
                                }
                                Ok(()) => {
                                    use_saved = Some(name.to_owned());
                                    panel.message.clear();
                                }
                            }
                        }
                    }
                }
            });
        });
        if let Some(name) = use_saved {
            match panel.activate(&name, &self.prefs.calculations[&name], Arc::make_mut(&mut self.log)) {
                Ok(i) => {
                    self.visible.retain(|&slot| slot != i);
                    self.visible.insert(0, i);
                    panel.message.clear();
                    for m in &mut self.maps {
                        m.reset();
                    }
                }
                Err(e) => panel.message = e,
            }
        }
        if !panel.message.is_empty() {
            ui.colored_label(ui::warning(), &panel.message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_expression_obeys_precedence_and_rejects_invalid_values() {
        let x = [2.; MAX_INPUTS];
        assert_eq!(Expr::parse("A + B * (C - 5.5)", 3).unwrap().eval(&x), Some(-5.));
        assert_eq!(Expr::parse("-A + B / C", 3).unwrap().eval(&x), Some(-1.));
        assert_eq!(Expr::parse("A / (B-C)", 3).unwrap().eval(&x), None);
        for text in ["", "A * D", "A B C", "A + B", "A+B+C)", "A + B + C$"] {
            assert!(Expr::parse(text, 3).is_err());
        }
    }

    #[test]
    fn restored_live_expression_tracks_units_reorder_gaps_expiry_and_ambiguity() {
        let make = |id: &str, unit: &str, v: f64| Channel {
            source: "ECU".into(),
            id: id.into(),
            unit: unit.into(),
            samples: vec![numeric(0., v)],
            rate_hz: Some(10.),
            ..Default::default()
        };
        let mut log = Log {
            channels: vec![make("actual", "bar", 1.), make("requested", "kPa", 200.), make("baseline", "kPa", 10.)],
            ..Default::default()
        };
        let mut recipe = Recipe {
            inputs: log.channels.iter().map(Input::from).collect(),
            unit: "kPa".into(),
            expression: "(A + B) / 2 - C".into(),
            ..Default::default()
        };
        recipe.inputs[0].unit = "kPa".into();
        let mut prefs = Preferences::default();
        prefs.calculations.insert("Mean".into(), recipe.clone());
        prefs.layouts.insert("test".into(), vec![Trace { source: SOURCE.into(), id: "Mean".into(), unit: "kPa".into() }]);
        let prefs: Preferences = serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        log.channels.reverse();
        let mut panel = Panel::default();
        panel.restore(&prefs.layouts["test"], &prefs, &mut log);
        let mut required = HashSet::new();
        let mut update = |p: &mut Panel, l: &mut Log, t: f64| {
            p.update(l, t, &mut required);
        };
        assert_eq!(log.channels[3].at(0., &[]), Some(140.));
        log.channels[0].samples.push(numeric(0.2, 30.));
        update(&mut panel, &mut log, 0.2);
        assert_eq!(log.channels[3].at(0.2, &[]), Some(120.));
        update(&mut panel, &mut log, 0.31);
        assert!(log.channels[3].at(0.31, &[]).is_none());
        for ch in &mut log.channels[..3] {
            ch.samples.push(numeric(0.4, 1.));
        }
        update(&mut panel, &mut log, 0.4);
        assert_eq!(log.channels[3].at(0.4, &[]), Some(49.5));
        log.gaps.push(Gap { start: 0.41, end: 0.44, ..Default::default() });
        log.channels[1].samples.push(numeric(0.45, 3.));
        update(&mut panel, &mut log, 0.45);
        assert!(log.channels[3].at(0.45, &log.gaps).is_none());
        log.channels.push(log.channels[1].clone());
        update(&mut panel, &mut log, 0.5);
        assert!(log.channels[3].samples.is_empty());
        assert!(panel.active["Mean"].problem.as_ref().unwrap().contains("Ambiguous"));
        assert_eq!(required.len(), 3);
        log.channels.clear();
        assert!(recipe.resolve(&log).unwrap_err().contains("Missing"));
        log.channels.push(make("actual", "", 1.));
        recipe.inputs[0] = Input::from(&log.channels[0]);
        assert!(recipe.resolve(&log).unwrap_err().contains("conversion"));
        recipe.inputs[0].unit = "bar".into();
        assert!(recipe.resolve(&log).unwrap_err().contains("conversion"));
    }
}
