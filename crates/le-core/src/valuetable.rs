//! Value tables (`docs/LTDEF-FORMAT.md` section 7): number-to-text tables a pack
//! holds once and several maps share.
//!
//! A table is a list of entries and an optional default. An entry names one
//! stored number (`from` alone) or a range of them (`from` to `to`, both
//! included). The first entry that matches a number wins. `{value}` in a text
//! is replaced by the stored number; the default text is shown for a number no
//! entry matches (and may use `{value}` too). An entry can also give the cell a
//! colour and a tooltip.
//!
//! A map names a table by its ID (`MapDef::value_table`). The map does not
//! hold the table, so to show text a map is first given its table
//! ([`crate::maps::Pack::with_table`]); a map that has not been given it shows
//! plain numbers. The one lookup here serves the map's own number-to-text list
//! as well (`MapDef::text_of`), so both read the same way.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// The most entries a table may have.
pub const MAX_ENTRIES: usize = crate::limits::MAX_VALUE_TABLE_ENTRIES;
/// The longest tooltip of an entry, in bytes.
pub const MAX_TOOLTIP: usize = crate::limits::MAX_VALUE_TOOLTIP;

/// One line of a table: a stored number, or a range of them, and its text.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ValueEntry {
    pub from: i64,
    /// The last number of a range; `None` for one number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    pub text: String,
    /// The colour of a cell with this value, as `#RRGGBB`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<String>,
    /// More about the value, shown when the mouse is over the cell. One line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<String>,
}

impl ValueEntry {
    pub fn new(from: i64, to: Option<i64>, text: &str) -> ValueEntry {
        ValueEntry { from, to, text: text.to_string(), colour: None, tooltip: None }
    }

    /// The red, green and blue of its colour.
    pub fn rgb(&self) -> Option<[u8; 3]> {
        self.colour.as_deref().and_then(parse_colour)
    }

    pub fn matches(&self, n: f64) -> bool {
        let to = self.to.unwrap_or(self.from);
        n >= self.from as f64 && n <= to as f64 && (self.to.is_some() || n == self.from as f64)
    }
}

/// `#RRGGBB` as red, green and blue.
pub fn parse_colour(text: &str) -> Option<[u8; 3]> {
    let hex = text.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let n = u32::from_str_radix(hex, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// A shared number-to-text table.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ValueTable {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub entries: Vec<ValueEntry>,
    /// Shown for a number no entry matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

/// A stored number as `{value}` writes it: whole numbers without a point.
fn number_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", n as i64) } else { format!("{n}") }
}

fn expand(text: &str, n: f64) -> String {
    if text.contains("{value}") { text.replace("{value}", &number_text(n)) } else { text.to_string() }
}

impl ValueTable {
    pub fn new(id: &str, name: &str) -> ValueTable {
        ValueTable { id: id.to_string(), name: name.to_string(), entries: Vec::new(), default: None }
    }

    /// The entry that names stored number `n`: the first that matches.
    pub fn entry_for(&self, n: f64) -> Option<&ValueEntry> {
        self.entries.iter().find(|e| e.matches(n))
    }

    /// The tooltip for stored number `n`, with `{value}` replaced.
    pub fn tooltip_for(&self, n: f64) -> Option<String> {
        self.entry_for(n)?.tooltip.as_deref().map(|t| expand(t, n))
    }

    /// The text for stored number `n`: the first entry that matches, else the
    /// default, else nothing.
    pub fn text_for(&self, n: f64) -> Option<String> {
        if n.is_nan() {
            return None;
        }
        match self.entry_for(n) {
            Some(e) => Some(expand(&e.text, n)),
            None => self.default.as_deref().map(|d| expand(d, n)),
        }
    }

    /// The stored number a typed text names (case ignored), for typing it back:
    /// the entry whose text it is (the first number of a range), or, for a
    /// text with `{value}`, the number typed in its place if the entry has it.
    /// Only a number that shows as the text again is given.
    pub fn number_for(&self, typed: &str) -> Option<f64> {
        let typed = typed.trim();
        if typed.is_empty() {
            return None;
        }
        let lower = typed.to_lowercase();
        for e in &self.entries {
            let n = match e.text.find("{value}") {
                None => (e.text.trim().to_lowercase() == lower).then_some(e.from as f64),
                Some(at) => {
                    let (pre, post) = (e.text[..at].to_lowercase(), e.text[at + "{value}".len()..].to_lowercase());
                    let rest = lower.strip_prefix(pre.as_str()).and_then(|r| r.strip_suffix(post.as_str()));
                    rest.and_then(|r| r.trim().parse::<f64>().ok()).filter(|n| n.is_finite() && e.matches(*n))
                }
            };
            if let Some(n) = n
                && self.text_for(n).is_some_and(|t| t.trim().to_lowercase() == lower)
            {
                return Some(n);
            }
        }
        None
    }

    /// The widest a shown text can be, in characters.
    pub fn max_chars(&self) -> usize {
        let width = |t: &str| t.chars().count() + if t.contains("{value}") { 11 } else { 0 };
        self.entries.iter().map(|e| width(&e.text)).chain(self.default.iter().map(|d| width(d))).max().unwrap_or(0)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !crate::project::is_safe_id(&self.id) {
            return Err(format!("\"{}\" is not a valid value table ID", self.id));
        }
        let what = if self.name.trim().is_empty() { self.id.clone() } else { self.name.trim().to_string() };
        if self.entries.len() > MAX_ENTRIES {
            return Err(format!("value table \"{what}\" has {} entries; the most allowed is {MAX_ENTRIES}", self.entries.len()));
        }
        for (i, e) in self.entries.iter().enumerate() {
            if e.text.trim().is_empty() {
                return Err(format!("entry {} of value table \"{what}\" has no text", i + 1));
            }
            if let Some(to) = e.to
                && to < e.from
            {
                return Err(format!("entry {} of value table \"{what}\" ends ({to}) before it starts ({})", i + 1, e.from));
            }
            if e.colour.is_some() && e.rgb().is_none() {
                return Err(format!("the colour of entry {} of value table \"{what}\" is not #RRGGBB", i + 1));
            }
            if let Some(t) = &e.tooltip {
                check_tooltip(t).map_err(|why| format!("the tooltip of entry {} of value table \"{what}\" {why}", i + 1))?;
            }
        }
        if self.default.as_deref().is_some_and(|d| d.trim().is_empty()) {
            return Err(format!("the default text of value table \"{what}\" is empty"));
        }
        Ok(())
    }
}

fn check_tooltip(text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("is empty".into());
    }
    if text.len() > MAX_TOOLTIP {
        return Err(format!("is longer than {MAX_TOOLTIP} bytes"));
    }
    if text.chars().any(char::is_control) {
        return Err("is not one line of plain text".into());
    }
    Ok(())
}

/// A value table's entries as lines, as [`parse_entries`] reads them:
/// `0 = Neutral`, `1..6 = Gear {value}`, `7 #FF8800 "Stays in third" = Limp home`.
pub fn entries_text(entries: &[ValueEntry]) -> String {
    let line = |e: &ValueEntry| {
        let mut left = match e.to {
            Some(to) => format!("{}..{to}", e.from),
            None => e.from.to_string(),
        };
        if let Some(c) = &e.colour {
            left.push_str(&format!(" {c}"));
        }
        if let Some(t) = &e.tooltip {
            left.push_str(&format!(" \"{}\"", t.replace('"', "\"\"")));
        }
        format!("{left} = {}", e.text)
    };
    entries.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// What stands before the `=` of a line, and the text after it. A quoted
/// tooltip may hold a `=` itself; without quotes the first one divides.
fn split_line(line: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '=' if !quoted => return Some((&line[..i], &line[i + 1..])),
            _ => {}
        }
    }
    None
}

/// The optional colour and tooltip after a line's number or range.
fn parse_look(text: &str) -> Result<(Option<String>, Option<String>), String> {
    let (colour, rest) = match text.strip_prefix('#') {
        Some(_) => {
            let end = text.find(|c: char| c == '"' || c.is_whitespace()).unwrap_or(text.len());
            let (c, rest) = text.split_at(end);
            if parse_colour(c).is_none() {
                return Err(format!("\"{c}\" is not a colour: write # and six hex digits, e.g. #FF8800"));
            }
            (Some(c.to_uppercase()), rest.trim())
        }
        None => (None, text),
    };
    if rest.is_empty() {
        return Ok((colour, None));
    }
    let tooltip = rest
        .strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .filter(|t| !t.replace("\"\"", "").contains('"'))
        .ok_or_else(|| format!("{rest}: write the tooltip last, in \"quotes\""))?
        .replace("\"\"", "\"");
    check_tooltip(&tooltip).map_err(|why| format!("the tooltip {why}"))?;
    Ok((colour, Some(tooltip)))
}

/// Read entries typed one to a line: a number (decimal or `0x` hex), or two
/// joined by `..` for an inclusive range, then `=` and the text. The order is
/// kept (the first match wins); a number may be listed more than once. Between
/// the number and the `=` a line can have a colour and then a tooltip in
/// quotes (`""` for a quote inside it).
pub fn parse_entries(text: &str) -> Result<Vec<ValueEntry>, String> {
    let number = |s: &str| -> Result<i64, String> {
        let s = s.trim();
        let (neg, digits) = match s.strip_prefix('-') {
            Some(d) => (true, d.trim()),
            None => (false, s),
        };
        let n = match digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
            Some(h) => i64::from_str_radix(h, 16).ok(),
            None => digits.parse::<i64>().ok(),
        }
        .ok_or_else(|| format!("\"{s}\" is not a whole number"))?;
        Ok(if neg { -n } else { n })
    };
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let Some((left, text)) = split_line(line) else {
            return Err(format!("\"{line}\": write each as number = text, or from..to = text"));
        };
        let text = text.trim();
        let (left, look) = left.split_at(left.find(['#', '"']).unwrap_or(left.len()));
        let (from, to) = match left.split_once("..") {
            Some((a, b)) => (number(a)?, Some(number(b)?)),
            None => (number(left)?, None),
        };
        if text.is_empty() {
            return Err(format!("{from} has no text"));
        }
        if let Some(to) = to
            && to < from
        {
            return Err(format!("{from}..{to} ends before it starts"));
        }
        let (colour, tooltip) = parse_look(look.trim()).map_err(|e| format!("{from}: {e}"))?;
        out.push(ValueEntry { from, to, text: text.to_string(), colour, tooltip });
    }
    if out.len() > MAX_ENTRIES {
        return Err(format!("{} entries is more than the {MAX_ENTRIES} a table may have", out.len()));
    }
    Ok(out)
}

/// The table a map was given (see the module docs). Never saved, and not part
/// of what makes two maps equal.
#[derive(Clone, Default)]
pub struct Resolved(pub Option<Arc<ValueTable>>);

impl PartialEq for Resolved {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for Resolved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            Some(t) => write!(f, "Resolved({})", t.id),
            None => f.write_str("Resolved(none)"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gear() -> ValueTable {
        ValueTable {
            id: "gear".into(),
            name: "Gear".into(),
            entries: vec![
                ValueEntry::new(0, None, "Neutral"),
                ValueEntry::new(1, Some(6), "Gear {value}"),
                ValueEntry::new(3, None, "Never (shadowed)"),
                ValueEntry::new(-1, None, "Reverse"),
            ],
            default: Some("Unknown".into()),
        }
    }

    #[test]
    fn entries_are_typed_as_lines_and_read_back() {
        let t = gear();
        let text = entries_text(&t.entries);
        assert_eq!(text, "0 = Neutral\n1..6 = Gear {value}\n3 = Never (shadowed)\n-1 = Reverse");
        assert_eq!(parse_entries(&text).unwrap(), t.entries);
        assert_eq!(
            parse_entries("  0x10 .. 0x1F = Hex range  \n\n -5..-1 = Below = zero\n").unwrap(),
            vec![ValueEntry::new(16, Some(31), "Hex range"), ValueEntry::new(-5, Some(-1), "Below = zero"),]
        );
        for bad in ["0 Neutral", "x = Text", "5..2 = Back", "3 =", "1..z = T"] {
            assert!(parse_entries(bad).is_err(), "{bad}");
        }
        assert!(parse_entries("").unwrap().is_empty());
    }

    #[test]
    fn a_line_can_have_a_colour_and_a_tooltip() {
        let text = "0 #FF8800 = Off\n1..6 #00AA00 \"Any \"\"forward\"\" gear, ratio = {value}\" = Gear {value} = on\n7 \"Note\" = Limp";
        let entries = parse_entries(text).unwrap();
        assert_eq!(entries[0], ValueEntry { colour: Some("#FF8800".into()), ..ValueEntry::new(0, None, "Off") });
        assert_eq!(entries[1].tooltip.as_deref(), Some("Any \"forward\" gear, ratio = {value}"));
        assert_eq!((entries[1].rgb(), entries[1].text.as_str()), (Some([0, 0xAA, 0]), "Gear {value} = on"));
        assert_eq!((entries[2].colour.as_ref(), entries[2].tooltip.as_deref()), (None, Some("Note")));
        assert_eq!(entries_text(&entries), text, "written as typed");
        assert_eq!(parse_entries("0#ff8800=Off").unwrap()[0].colour.as_deref(), Some("#FF8800"));
        let table = ValueTable { entries, ..ValueTable::new("t", "T") };
        assert!(table.validate().is_ok());
        assert_eq!(table.tooltip_for(4.0).as_deref(), Some("Any \"forward\" gear, ratio = 4"));
        assert_eq!((table.tooltip_for(0.0), table.tooltip_for(99.0)), (None, None));
        for bad in ["0 #F80 = T", "0 red = T", "0 #FF8800 note = T", "0 \"a = T", "0 \"\" = T", "0 \"a\" #FF8800 = T", "#FF8800 = T"] {
            assert!(parse_entries(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn quotes_and_colours_in_a_text_are_only_text() {
        for (line, text) in [("0 = #FF8800", "#FF8800"), ("1 = \"On\"", "\"On\""), ("2 = a \"b = c", "a \"b = c")] {
            let e = &parse_entries(line).unwrap()[0];
            assert_eq!((e.text.as_str(), &e.colour, &e.tooltip), (text, &None, &None));
        }
    }

    #[test]
    fn a_bad_colour_or_tooltip_is_not_valid() {
        let with = |colour: Option<&str>, tooltip: Option<String>| {
            let mut t = gear();
            (t.entries[0].colour, t.entries[0].tooltip) = (colour.map(Into::into), tooltip);
            t.validate()
        };
        assert!(with(Some("#0a0B0c"), Some("x".repeat(MAX_TOOLTIP))).is_ok());
        for colour in ["", "red", "#12345", "#1234567", "#12345é", "#+12345"] {
            assert!(with(Some(colour), None).unwrap_err().contains("#RRGGBB"), "{colour}");
        }
        for tooltip in [" ".to_string(), "two\nlines".into(), "x".repeat(MAX_TOOLTIP + 1)] {
            assert!(with(None, Some(tooltip)).unwrap_err().contains("tooltip"));
        }
    }

    #[test]
    fn lookup_rules() {
        let t = gear();
        assert_eq!(t.text_for(0.0).as_deref(), Some("Neutral"), "from alone is one value");
        assert_eq!(t.text_for(1.0).as_deref(), Some("Gear 1"), "a range includes both ends");
        assert_eq!(t.text_for(6.0).as_deref(), Some("Gear 6"));
        assert_eq!(t.text_for(3.0).as_deref(), Some("Gear 3"), "the first entry that matches wins");
        assert_eq!(t.text_for(-1.0).as_deref(), Some("Reverse"));
        assert_eq!(t.text_for(7.0).as_deref(), Some("Unknown"), "the default when nothing matches");
        assert_eq!(t.text_for(0.5).as_deref(), Some("Unknown"), "a single value is exactly that number");
        assert_eq!(t.text_for(2.5).as_deref(), Some("Gear 2.5"), "a range holds the numbers between");
        assert_eq!(t.text_for(f64::NAN), None);
        let mut none = gear();
        none.default = None;
        assert_eq!(none.text_for(99.0), None, "no default: no text");
        assert_eq!(ValueTable::new("e", "Empty").text_for(0.0), None);
        // {value} in the default too.
        none.default = Some("Unknown ({value})".into());
        assert_eq!(none.text_for(99.0).as_deref(), Some("Unknown (99)"));
        // Every {value} is replaced.
        let two = ValueTable { entries: vec![ValueEntry::new(5, Some(5), "{value} = {value}")], ..ValueTable::new("t", "") };
        assert_eq!(two.text_for(5.0).as_deref(), Some("5 = 5"));
        assert_eq!(gear().max_chars(), "Gear {value}".len() + 11, "room for the number {{value}} becomes");
        assert!(ValueEntry::new(2, Some(2), "x").matches(2.0));
    }

    #[test]
    fn a_text_typed_back_names_its_number() {
        let t = gear();
        assert_eq!(t.number_for("neutral"), Some(0.0));
        assert_eq!(t.number_for("  Reverse "), Some(-1.0));
        assert_eq!(t.number_for("Gear 4"), Some(4.0), "the number typed in {{value}}'s place");
        assert_eq!(t.number_for("gear 6"), Some(6.0));
        assert_eq!(t.number_for("Gear 7"), None, "outside the range");
        assert_eq!(t.number_for("Gear x"), None);
        assert_eq!(t.number_for("Unknown"), None, "the default names no one number");
        assert_eq!(t.number_for("Never (shadowed)"), None, "it would show as Gear 3");
        assert_eq!(t.number_for(""), None);
    }

    #[test]
    fn validation() {
        assert!(gear().validate().is_ok());
        let mut t = gear();
        t.id = "../x".into();
        assert!(t.validate().unwrap_err().contains("ID"));
        let mut t = gear();
        t.entries[1].to = Some(0);
        assert!(t.validate().unwrap_err().contains("before it starts"));
        let mut t = gear();
        t.entries[0].text = "  ".into();
        assert!(t.validate().unwrap_err().contains("no text"));
        let mut t = gear();
        t.default = Some(" ".into());
        assert!(t.validate().unwrap_err().contains("default"));
        let mut t = gear();
        t.entries = vec![ValueEntry::new(0, None, "a"); MAX_ENTRIES + 1];
        assert!(t.validate().unwrap_err().contains("entries"));
        // A range of one number is allowed.
        let mut t = gear();
        t.entries[1].to = Some(1);
        assert!(t.validate().is_ok());
    }

    #[test]
    fn serde_matches_the_spec() {
        let j = serde_json::to_value(gear()).unwrap();
        assert_eq!(
            j,
            serde_json::json!({ "id": "gear", "name": "Gear", "entries": [
                { "from": 0, "text": "Neutral" },
                { "from": 1, "to": 6, "text": "Gear {value}" },
                { "from": 3, "text": "Never (shadowed)" },
                { "from": -1, "text": "Reverse" }
            ], "default": "Unknown" })
        );
        let back: ValueTable = serde_json::from_value(j).unwrap();
        assert_eq!(back, gear());
        let bare: ValueTable = serde_json::from_str(r#"{ "id": "a", "entries": [], "future": 1 }"#).unwrap();
        assert_eq!((bare.name.as_str(), bare.default.is_none()), ("", true));
    }
}
