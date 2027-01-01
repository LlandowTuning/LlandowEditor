//! Navigation that is not plain cursor movement (SPEC3 HEX-11): go to an
//! offset, the position history behind it, and numbered bookmarks.

use std::collections::VecDeque;

use le_core::address::AddressMap;

use crate::grid::{MapLabel, NoteMark};

/// How many positions the go-to window lists, as WinOLS does.
pub const RECENT: usize = 16;

/// Read what was typed in the go-to window.
///
/// Offsets are hex: `1A2B`, `0x1A2B`, `$1A2B` or `1A2Bh`. A leading `+` or `-`
/// moves that far from the cursor. The answer is an offset inside the file.
pub fn parse_goto(text: &str, cursor: usize, len: usize) -> Result<usize, String> {
    let t = text.trim();
    let (sign, t) = match t.chars().next() {
        Some('+') => (1, t[1..].trim_start()),
        Some('-') => (-1, t[1..].trim_start()),
        _ => (0, t),
    };
    if t.is_empty() {
        return Err("type a hex offset, or + or - and a distance".into());
    }
    let digits = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .or_else(|| t.strip_prefix('$'))
        .or_else(|| t.strip_suffix('h'))
        .or_else(|| t.strip_suffix('H'))
        .unwrap_or(t);
    let Ok(value) = u64::from_str_radix(digits, 16) else {
        return Err(format!("\"{t}\" is not a hex number"));
    };
    let last = len.saturating_sub(1) as i128;
    let target = match sign {
        0 => value as i128,
        s => cursor as i128 + s * value as i128,
    };
    if target < 0 {
        return Err(format!("that is {:X} bytes before the start", -target));
    }
    if target > last {
        return Err(format!("past the end: the last offset is {last:X}"));
    }
    Ok(target as usize)
}

/// What the go-to window can go to besides offsets (SPEC3 HEX-3, HEX-11).
pub struct GotoContext<'a> {
    pub cursor: usize,
    pub len: usize,
    /// The element's regions, for logical addresses.
    pub addresses: &'a AddressMap,
    /// The address column shows logical addresses: a bare hex number is one.
    pub logical: bool,
    /// The enabled maps, by where their values start.
    pub maps: &'a [MapLabel],
    pub notes: &'a [NoteMark],
}

/// Most names and notes the go-to window lists.
pub const MATCHES: usize = 12;

/// Read what was typed in the go-to window, with maps, notes and logical addresses.
///
/// - a hex number: a file offset, or a logical address while the address
///   column shows them; `+`/`-` moves from the cursor in bytes;
/// - `@80001234` or `L 80001234`: a logical address, `F 1234`: a file offset;
/// - `map: name` or `note: text`, or any text that is not a hex number: the map
///   with that name, or the note with that text (one match, or an exact one).
pub fn resolve_goto(text: &str, ctx: &GotoContext) -> Result<usize, String> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let prefixed = |p: &str| lower.strip_prefix(p).map(|_| t[p.len()..].trim());
    if let Some(name) = prefixed("map:") {
        return one_map(name, ctx);
    }
    if let Some(words) = prefixed("note:") {
        return one_note(words, ctx);
    }
    if let Some(a) = t.strip_prefix('@').or_else(|| prefixed("l ")).or_else(|| prefixed("l:")) {
        return logical(a, ctx);
    }
    if let Some(f) = prefixed("f ").or_else(|| prefixed("f:")) {
        return parse_goto(f, ctx.cursor, ctx.len);
    }
    let relative = t.starts_with('+') || t.starts_with('-');
    let as_offset = if ctx.logical && !relative { logical(t, ctx) } else { parse_goto(t, ctx.cursor, ctx.len) };
    match as_offset {
        Ok(at) => Ok(at),
        // Not a number: a map name or a note's text.
        Err(_) if !relative && hex_value(t).is_none() && !t.is_empty() => one_map(t, ctx).or_else(|_| one_note(t, ctx)).map_err(|_| {
            let n = goto_matches(t, ctx).len();
            if n > 1 { format!("{n} maps or notes match \"{t}\"; pick one below") } else { format!("no map, note or address \"{t}\"") }
        }),
        Err(e) => Err(e),
    }
}

/// A hex number with the go-to window's prefixes and suffix.
fn hex_value(t: &str) -> Option<u64> {
    let d = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .or_else(|| t.strip_prefix('$'))
        .or_else(|| t.strip_suffix('h'))
        .or_else(|| t.strip_suffix('H'))
        .unwrap_or(t);
    u64::from_str_radix(d, 16).ok()
}

fn logical(text: &str, ctx: &GotoContext) -> Result<usize, String> {
    let Some(a) = hex_value(text.trim()) else {
        return Err(format!("\"{}\" is not a hex address", text.trim()));
    };
    ctx.addresses.to_file(a).map(|o| o as usize)
}

fn one_map(name: &str, ctx: &GotoContext) -> Result<usize, String> {
    let n = name.to_lowercase();
    if let Some(m) = ctx.maps.iter().find(|m| m.text.to_lowercase() == n) {
        return Ok(m.range.start);
    }
    let hits: Vec<&MapLabel> = ctx.maps.iter().filter(|m| m.text.to_lowercase().contains(&n)).collect();
    match hits.as_slice() {
        [m] => Ok(m.range.start),
        [] => Err(format!("no map called \"{name}\"")),
        _ => Err(format!("{} maps match \"{name}\"; pick one below", hits.len())),
    }
}

fn one_note(words: &str, ctx: &GotoContext) -> Result<usize, String> {
    let hits = note_matches(words, ctx);
    match hits.as_slice() {
        [n] => Ok(n.range.start),
        [] => Err(format!("no note with \"{words}\"")),
        _ => match hits.iter().find(|n| n.title.eq_ignore_ascii_case(words)) {
            Some(n) => Ok(n.range.start),
            None => Err(format!("{} notes match \"{words}\"; pick one below", hits.len())),
        },
    }
}

fn note_matches<'a>(words: &str, ctx: &GotoContext<'a>) -> Vec<&'a NoteMark> {
    let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    ctx.notes.iter().filter(|n| words.iter().all(|w| n.title.to_lowercase().contains(w.as_str()))).collect()
}

/// Maps and notes matching what was typed, for the go-to window to list:
/// (what to show, where it starts). Maps first.
pub fn goto_matches(text: &str, ctx: &GotoContext) -> Vec<(String, usize)> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let (maps, notes, t) = if let Some(r) = lower.strip_prefix("map:") {
        (true, false, t[t.len() - r.len()..].trim())
    } else if let Some(r) = lower.strip_prefix("note:") {
        (false, true, t[t.len() - r.len()..].trim())
    } else {
        (true, true, t)
    };
    if t.len() < 2 && !(maps ^ notes) {
        return Vec::new();
    }
    let mut out = Vec::new();
    if maps {
        let n = t.to_lowercase();
        out.extend(
            ctx.maps
                .iter()
                .filter(|m| m.text.to_lowercase().contains(&n))
                .take(MATCHES)
                .map(|m| (format!("map   {}", m.text), m.range.start)),
        );
    }
    if notes {
        out.extend(
            note_matches(t, ctx)
                .into_iter()
                .take(MATCHES)
                .map(|n| (format!("{}  {}", if n.marker { "marker" } else { "note  " }, n.title), n.range.start)),
        );
    }
    out
}

/// Under the go-to window's box: the maps and notes that match, and the
/// address-column switch. Returns where to go if one was clicked.
pub fn goto_extras(ui: &mut eframe::egui::Ui, text: &str, ctx: &GotoContext) -> Option<usize> {
    use eframe::egui;
    let mut target = None;
    let matches = goto_matches(text, ctx);
    if !matches.is_empty() {
        ui.separator();
        for (label, at) in matches {
            let r = ui.add(egui::Button::new(egui::RichText::new(format!("{at:08X}  {label}")).monospace()).frame(false));
            if r.clicked() {
                target = Some(at);
            }
        }
    }
    let what = if ctx.logical {
        "Using logical addresses. Ctrl+Shift+A switches to file offsets."
    } else {
        "Using file offsets. Prefix a logical address with @ or L."
    };
    ui.weak(what);
    ui.weak("Use map: or note: before a name to narrow the search.");
    target
}

/// Where the cursor was before each jump, for back and forward (`Alt+←`/`Alt+→`)
/// and for the go-to window's list.
#[derive(Default)]
pub struct History {
    back: Vec<usize>,
    forward: Vec<usize>,
    recent: VecDeque<usize>,
}

impl History {
    /// A jump from `from` is about to happen.
    pub fn leaving(&mut self, from: usize) {
        if self.back.last() != Some(&from) {
            self.back.push(from);
        }
        self.forward.clear();
        self.remember(from);
    }

    /// Where to go back to from `here`, if anywhere.
    pub fn back(&mut self, here: usize) -> Option<usize> {
        let to = self.back.pop()?;
        self.forward.push(here);
        Some(to)
    }

    pub fn forward(&mut self, here: usize) -> Option<usize> {
        let to = self.forward.pop()?;
        self.back.push(here);
        Some(to)
    }

    /// The last positions left by a jump, newest first, each once.
    pub fn recent(&self) -> impl Iterator<Item = usize> + '_ {
        self.recent.iter().copied()
    }

    fn remember(&mut self, at: usize) {
        self.recent.retain(|&p| p != at);
        self.recent.push_front(at);
        self.recent.truncate(RECENT);
    }
}

/// Numbered bookmarks `0`–`9` (`Ctrl+Shift+digit` sets, `Ctrl+digit` jumps).
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Bookmarks {
    slots: [Option<usize>; 10],
    /// Set when a bookmark changes, until the owner saves them.
    pub changed: bool,
}

impl Bookmarks {
    pub fn get(&self, slot: u8) -> Option<usize> {
        self.slots.get(slot as usize).copied().flatten()
    }

    /// Set a slot, or clear it if it already holds `offset`.
    /// Returns whether it is now set.
    pub fn toggle(&mut self, slot: u8, offset: usize) -> bool {
        let Some(s) = self.slots.get_mut(slot as usize) else { return false };
        *s = if *s == Some(offset) { None } else { Some(offset) };
        self.changed = true;
        s.is_some()
    }

    pub fn load(&mut self, saved: impl IntoIterator<Item = (u8, usize)>) {
        self.slots = [None; 10];
        for (slot, offset) in saved {
            if let Some(s) = self.slots.get_mut(slot as usize) {
                *s = Some(offset);
            }
        }
        self.changed = false;
    }

    /// Set slots in order.
    pub fn iter(&self) -> impl Iterator<Item = (u8, usize)> + '_ {
        self.slots.iter().enumerate().filter_map(|(i, s)| s.map(|o| (i as u8, o)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goto_reads_absolute_and_relative_hex() {
        let len = 0x80_0000;
        assert_eq!(parse_goto("1A2B", 0, len), Ok(0x1A2B));
        assert_eq!(parse_goto(" 0x10 ", 0, len), Ok(0x10));
        assert_eq!(parse_goto("$ff", 0, len), Ok(0xFF));
        assert_eq!(parse_goto("7FFFFFh", 0, len), Ok(0x7F_FFFF));
        assert_eq!(parse_goto("+100", 0x200, len), Ok(0x300));
        assert_eq!(parse_goto("- 0x80", 0x200, len), Ok(0x180));
        assert!(parse_goto("-201", 0x200, len).unwrap_err().contains("before the start"));
        assert!(parse_goto("800000", 0, len).unwrap_err().contains("7FFFFF"));
        assert!(parse_goto("xyz", 0, len).unwrap_err().contains("not a hex number"));
        assert!(parse_goto("", 0, len).is_err());
        assert!(parse_goto("+", 0, len).is_err());
        assert!(parse_goto("FFFFFFFFFFFFFFFFFF", 0, len).is_err(), "too long for any file");
    }

    #[test]
    fn history_goes_back_and_forward_and_lists_each_position_once() {
        let mut h = History::default();
        h.leaving(0x10);
        h.leaving(0x20);
        h.leaving(0x10);
        assert_eq!(h.recent().collect::<Vec<_>>(), vec![0x10, 0x20]);
        assert_eq!(h.back(0x30), Some(0x10));
        assert_eq!(h.back(0x10), Some(0x20));
        assert_eq!(h.forward(0x20), Some(0x10));
        assert_eq!(h.forward(0x10), Some(0x30));
        assert_eq!(h.forward(0x30), None);
        h.leaving(0x40);
        assert_eq!(h.forward(0x50), None, "a new jump clears forward");
        for i in 0..40 {
            h.leaving(i * 0x100);
        }
        assert_eq!(h.recent().count(), RECENT);
    }

    #[test]
    fn a_bookmark_set_twice_at_the_same_place_is_cleared() {
        let mut b = Bookmarks::default();
        assert!(b.toggle(3, 0x40));
        assert!(b.changed);
        assert!(b.toggle(3, 0x80), "a different place moves it");
        assert_eq!(b.get(3), Some(0x80));
        assert!(!b.toggle(3, 0x80));
        assert_eq!(b.get(3), None);
        assert!(!b.toggle(10, 0), "only 0-9");
        b.load([(1, 5), (9, 6)]);
        assert!(!b.changed);
        assert_eq!(b.iter().collect::<Vec<_>>(), vec![(1, 5), (9, 6)]);
    }

    fn maps() -> Vec<MapLabel> {
        ["Boost limit", "Boost target", "Lambda", "DEAD"]
            .iter()
            .enumerate()
            .map(|(i, n)| MapLabel {
                layout: None,
                axes: Vec::new(),
                range: 0x1000 * (i + 1)..0x1000 * (i + 1) + 0x20,
                text: n.to_string(),
                pack_id: "p".into(),
                map_id: n.to_string(),
                step: 2,
                potential: false,
            })
            .collect()
    }

    fn notes() -> Vec<NoteMark> {
        vec![
            NoteMark { range: 0x500..0x501, id: "a".into(), title: "checksum block".into(), marker: false },
            NoteMark { range: 0x600..0x602, id: "b".into(), title: "find: 12 34".into(), marker: true },
        ]
    }

    fn tricore() -> AddressMap {
        use le_core::address::Span;
        use le_core::project::RegionKind;
        AddressMap::new(
            vec![
                Span { kind: RegionKind::Flash, start: 0x8000_0000, length: 0x8000, offset: Some(0) },
                Span { kind: RegionKind::Ram, start: 0xD000_0000, length: 0x1000, offset: None },
            ],
            0x8000,
        )
    }

    #[test]
    fn goto_finds_logical_addresses_maps_and_notes() {
        let (maps, notes, addresses) = (maps(), notes(), tricore());
        let mut ctx = GotoContext { cursor: 0x100, len: 0x8000, addresses: &addresses, logical: false, maps: &maps, notes: &notes };
        assert_eq!(resolve_goto("1A2B", &ctx), Ok(0x1A2B));
        assert_eq!(resolve_goto("@80001A2B", &ctx), Ok(0x1A2B));
        assert_eq!(resolve_goto("L 0x80000010", &ctx), Ok(0x10));
        assert!(resolve_goto("@D0000000", &ctx).unwrap_err().contains("Ram"));
        assert!(resolve_goto("@1234", &ctx).unwrap_err().contains("no region"));
        // A name: the map with exactly that name, or the only one containing it.
        assert_eq!(resolve_goto("lambda", &ctx), Ok(0x3000));
        assert_eq!(resolve_goto("Boost target", &ctx), Ok(0x2000));
        assert!(resolve_goto("boost", &ctx).unwrap_err().contains("pick one below"));
        // DEAD is hex, so it is an offset unless map: says otherwise.
        assert!(resolve_goto("DEAD", &ctx).unwrap_err().contains("past the end"), "an offset, not the map");
        assert_eq!(resolve_goto("map: DEAD", &ctx), Ok(0x4000));
        assert_eq!(resolve_goto("checksum", &ctx), Ok(0x500));
        assert_eq!(resolve_goto("note: 12 34", &ctx), Ok(0x600));
        assert!(resolve_goto("nothing like it", &ctx).unwrap_err().contains("no map, note or address"));
        assert_eq!(goto_matches("boost", &ctx).len(), 2);
        assert_eq!(goto_matches("note: find", &ctx), vec![("marker  find: 12 34".to_string(), 0x600)]);
        // With the address column on logical addresses, a bare number is one; + and - stay bytes.
        ctx.logical = true;
        assert_eq!(resolve_goto("80000040", &ctx), Ok(0x40));
        assert_eq!(resolve_goto("+10", &ctx), Ok(0x110));
        assert_eq!(resolve_goto("F 40", &ctx), Ok(0x40));
        assert!(resolve_goto("40", &ctx).unwrap_err().contains("no region"));
    }

    #[test]
    fn goto_lists_matches_and_a_click_goes_there() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;
        struct State {
            text: String,
            target: Option<usize>,
        }
        let mut h = Harness::builder().with_size([600.0, 400.0]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, s: &mut State| {
                let (maps, notes, addresses) = (maps(), notes(), tricore());
                let ctx = GotoContext { cursor: 0, len: 0x8000, addresses: &addresses, logical: false, maps: &maps, notes: &notes };
                if let Some(t) = goto_extras(ui, &s.text, &ctx) {
                    s.target = Some(t);
                }
            },
            State { text: "boost".into(), target: None },
        );
        h.run();
        assert!(h.query_by_label_contains("Lambda").is_none());
        h.get_by_label_contains("Boost target").click();
        h.run();
        assert_eq!(h.state().target, Some(0x2000));
        h.state_mut().text = "checksum".into();
        h.run();
        h.get_by_label_contains("checksum block").click();
        h.run();
        assert_eq!(h.state().target, Some(0x500));
    }
}
