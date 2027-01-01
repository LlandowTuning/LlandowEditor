//! One table of what each key does (SPEC3 UX-3, Appendix C). The hex view,
//! the main window and the shortcut list all read it, and the Keys page of the
//! Preferences window changes it. Fixed commands are listed separately.
//!
//! The table in use lives in the egui context, so each window (and each test
//! harness) has its own. Without one installed the defaults apply.
//!
//! Single keys with no Ctrl or Alt (`E`, `+`, `%`, `#`) act on the text they
//! type, as they always have: they yield to text entry and to editing a cell,
//! and work whatever the keyboard layout. A key press that runs a command
//! swallows the text it would also type.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use eframe::egui::{self, Event, Key, Modifiers};

/// A key and its modifiers, or a typed character for keys egui has no name
/// for (`%`, `#`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    Key { key: Key, ctrl: bool, shift: bool, alt: bool },
    Char(char),
}

impl Binding {
    pub const fn key(key: Key) -> Self {
        Binding::Key { key, ctrl: false, shift: false, alt: false }
    }
    pub const fn ctrl(key: Key) -> Self {
        Binding::Key { key, ctrl: true, shift: false, alt: false }
    }
    pub const fn shift(key: Key) -> Self {
        Binding::Key { key, ctrl: false, shift: true, alt: false }
    }
    pub const fn alt(key: Key) -> Self {
        Binding::Key { key, ctrl: false, shift: false, alt: true }
    }
    pub const fn ctrl_shift(key: Key) -> Self {
        Binding::Key { key, ctrl: true, shift: true, alt: false }
    }
    pub const fn ctrl_alt(key: Key) -> Self {
        Binding::Key { key, ctrl: true, shift: false, alt: true }
    }
    pub const fn alt_shift(key: Key) -> Self {
        Binding::Key { key, ctrl: false, shift: true, alt: true }
    }
    pub const fn all(key: Key) -> Self {
        Binding::Key { key, ctrl: true, shift: true, alt: true }
    }

    /// Acts on typed text rather than on the key event.
    pub fn is_typed(self) -> bool {
        match self {
            Binding::Char(_) => true,
            Binding::Key { key, ctrl, shift, alt } => !ctrl && !shift && !alt && types_text(key),
        }
    }

    pub fn is_fixed(self) -> bool {
        self.fixed_label().is_some()
    }

    fn fixed_label(self) -> Option<&'static str> {
        if let Some((_, label)) = fixed_binding(self) {
            return Some(label);
        }
        let Binding::Key { key, ctrl, alt, .. } = self else { return None };
        use Key::*;
        match key {
            ArrowUp | ArrowDown | ArrowLeft | ArrowRight | PageUp | PageDown | Home | End => Some("Cursor navigation"),
            Enter if !alt || ctrl => Some("Edit bytes in place"),
            Escape | Tab | Backspace => Some("Editing and keyboard navigation"),
            _ if ctrl && !alt && digit(key).is_some() => Some("Bookmarks"),
            _ => None,
        }
    }

    /// The same key as far as matching goes. Shift is not compared on a
    /// symbol key bound without it, since some layouts need Shift to type it.
    fn same(self, other: Binding) -> bool {
        match (self, other) {
            (Binding::Key { key: a, ctrl: c1, shift: s1, alt: a1 }, Binding::Key { key: b, ctrl: c2, shift: s2, alt: a2 }) => {
                a == b && c1 == c2 && a1 == a2 && (s1 == s2 || is_symbol(a))
            }
            (x, y) => x == y,
        }
    }

    /// A pressed key, with the physical key for digits typed with Shift
    /// (the logical key is then often `!` or the like).
    fn matches(self, key: Key, physical: Option<Key>, m: Modifiers) -> bool {
        let Binding::Key { key: want, ctrl, shift, alt } = self else { return false };
        let c = m.ctrl || m.command;
        if c != ctrl || m.alt != alt {
            return false;
        }
        if m.shift != shift && !(is_symbol(want) && !shift) {
            return false;
        }
        key == want || digit(want).is_some() && physical == Some(want)
    }

    /// As shown in menus and the shortcut list: `Ctrl+Shift+P`, `F3`, `+`, `%`.
    pub fn label(self) -> String {
        match self {
            Binding::Char(c) => c.to_string(),
            Binding::Key { key, ctrl, shift, alt } => {
                let mut s = String::new();
                if ctrl {
                    s.push_str("Ctrl+");
                }
                if alt {
                    s.push_str("Alt+");
                }
                if shift {
                    s.push_str("Shift+");
                }
                s.push_str(match key {
                    Key::Minus => "-",
                    Key::ArrowLeft => "←",
                    Key::ArrowRight => "→",
                    Key::ArrowUp => "↑",
                    Key::ArrowDown => "↓",
                    k => k.symbol_or_name(),
                });
                s
            }
        }
    }

    /// As saved in the settings: `Ctrl+Shift+P`, `Ctrl+Plus`, `%`.
    pub fn to_text(self) -> String {
        match self {
            Binding::Char(c) => c.to_string(),
            Binding::Key { key, ctrl, shift, alt } => {
                let mut s = String::new();
                for (on, name) in [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+")] {
                    if on {
                        s.push_str(name);
                    }
                }
                s.push_str(key.name());
                s
            }
        }
    }

    pub fn from_text(text: &str) -> Option<Binding> {
        let mut rest = text.trim();
        if rest.chars().count() == 1 {
            return Some(match Key::from_name(rest) {
                Some(key) => Binding::key(key),
                None => Binding::Char(rest.chars().next()?),
            });
        }
        let (mut ctrl, mut shift, mut alt) = (false, false, false);
        loop {
            if let Some(r) = rest.strip_prefix("Ctrl+") {
                ctrl = true;
                rest = r;
            } else if let Some(r) = rest.strip_prefix("Shift+") {
                shift = true;
                rest = r;
            } else if let Some(r) = rest.strip_prefix("Alt+") {
                alt = true;
                rest = r;
            } else {
                break;
            }
        }
        Some(Binding::Key { key: Key::from_name(rest)?, ctrl, shift, alt })
    }
}

fn digit(key: Key) -> Option<u8> {
    const KEYS: [Key; 10] = [Key::Num0, Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
    KEYS.iter().position(|&k| k == key).map(|d| d as u8)
}

/// Shift can turn the logical key into a symbol. Capture and dispatch must
/// agree on the digit underneath it, even with a previously saved binding.
pub(crate) fn bookmark_key(key: Key, physical: Option<Key>, m: Modifiers) -> Option<(Key, u8)> {
    if !(m.command || m.ctrl) || m.alt {
        return None;
    }
    let key = if digit(key).is_some() { key } else { physical? };
    Some((key, digit(key)?))
}

fn is_symbol(key: Key) -> bool {
    use Key::*;
    matches!(
        key,
        Colon
            | Comma
            | Backslash
            | Slash
            | Pipe
            | Questionmark
            | Exclamationmark
            | OpenBracket
            | CloseBracket
            | OpenCurlyBracket
            | CloseCurlyBracket
            | Backtick
            | Minus
            | Period
            | Plus
            | Equals
            | Semicolon
            | Quote
    )
}

/// The key types a character: letters, digits, symbols and space.
fn types_text(key: Key) -> bool {
    is_symbol(key) || digit(key).is_some() || key == Key::Space || key.name().len() == 1 && key.name().as_bytes()[0].is_ascii_uppercase()
}

/// The key that types `ch`, if egui has one.
fn key_for_char(ch: char) -> Option<Key> {
    if ch.is_whitespace() && ch != ' ' {
        return None;
    }
    Key::from_name(&ch.to_string())
}

macro_rules! actions {
    ($($name:ident: $id:literal, $group:literal, $label:literal, [$($b:expr),*];)*) => {
        /// Everything a key can be bound to.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Action {
            $($name,)*
        }

        /// Every action, in the order the shortcut list and the Keys page show them.
        pub const ACTIONS: &[Action] = &[$(Action::$name,)*];

        impl Action {
            /// Its name in the settings file; never changes.
            pub fn id(self) -> &'static str {
                match self { $(Action::$name => $id,)* }
            }
            pub fn group(self) -> &'static str {
                match self { $(Action::$name => $group,)* }
            }
            pub fn label(self) -> &'static str {
                match self { $(Action::$name => $label,)* }
            }
            pub fn defaults(self) -> Vec<Binding> {
                match self { $(Action::$name => vec![$($b),*],)* }
            }
            pub fn from_id(id: &str) -> Option<Action> {
                ACTIONS.iter().copied().find(|a| a.id() == id)
            }
        }
    };
}

impl Action {
    /// Lasts as long as its key is down, where the others run once per press.
    pub fn acts_while_held(self) -> bool {
        matches!(self, Action::PeekOriginal | Action::PeekDifference)
    }
}

use Binding as B;
actions! {
    Palette: "palette", "Window", "Command palette", [B::ctrl_shift(Key::P)];
    Help: "help", "Window", "Help for the window in front", [B::key(Key::F1)];
    Shortcuts: "shortcuts", "Window", "Keyboard shortcuts", [B::shift(Key::F1)];
    Preferences: "preferences", "Window", "Preferences", [];
    SaveVersion: "save-version", "Window", "Save version", [B::ctrl(Key::S)];
    GoTo: "goto", "Go", "Go to an address", [B::ctrl(Key::G)];
    Find: "find", "Go", "Find and replace", [B::ctrl(Key::F)];
    FindSelection: "find-selection", "Go", "Find the selected bytes", [B::ctrl_alt(Key::F)];
    FindNext: "find-next", "Go", "Next find hit", [B::key(Key::F3)];
    FindPrevious: "find-previous", "Go", "Previous find hit", [B::shift(Key::F3)];
    OriginHere: "origin-here", "Go", "Rows start at the cursor", [B::ctrl(Key::J)];
    Undo: "undo", "Edit", "Undo", [B::ctrl(Key::Z)];
    Redo: "redo", "Edit", "Redo", [B::ctrl(Key::Y), B::ctrl_shift(Key::Z)];
    ChangeSet: "change-set", "Edit", "Change the selection (set a value)", [B::key(Key::Equals)];
    ChangePercent: "change-percent", "Edit", "Change by a percentage", [B::Char('%')];
    ChangeRound: "change-round", "Edit", "Round the selection", [B::ctrl_alt(Key::R)];
    StepUp: "step-up", "Edit", "Step the selection up", [B::key(Key::Plus)];
    StepDown: "step-down", "Edit", "Step the selection down", [B::key(Key::Minus)];
    StepUpLarge: "step-up-large", "Edit", "Step up by the large step", [B::ctrl(Key::Plus), B::ctrl(Key::Equals)];
    StepDownLarge: "step-down-large", "Edit", "Step down by the large step", [B::ctrl(Key::Minus)];
    Interpolate: "interpolate", "Edit", "Interpolate the selection", [B::key(Key::I)];
    Repeat: "repeat", "Edit", "Repeat the last change", [B::key(Key::F9)];
    RestoreOriginal: "restore-original", "Edit", "Restore the selection from the marked Original", [B::key(Key::F11)];
    RestoreReference: "restore-reference", "Edit", "Restore the selection from the comparison reference", [B::shift(Key::F11)];
    DiffFirst: "diff-first", "Differences", "First difference", [B::key(Key::E)];
    DiffPrevious: "diff-previous", "Differences", "Previous difference", [B::key(Key::V)];
    DiffNext: "diff-next", "Differences", "Next difference", [B::key(Key::N)];
    DiffLast: "diff-last", "Differences", "Last difference", [B::key(Key::L)];
    Differences: "differences", "Differences", "Differences list", [B::key(Key::U), B::ctrl(Key::U)];
    ShowOriginal: "show-original", "Show", "Show the original values (toggle)", [B::shift(Key::O)];
    ShowDifference: "show-difference", "Show", "Show the difference (toggle)", [B::shift(Key::D)];
    ShowPercent: "show-percent", "Show", "Show the difference in percent (toggle)", [B::shift(Key::R)];
    PeekOriginal: "peek-original", "Show", "Show the original values (while held)", [B::key(Key::O)];
    PeekDifference: "peek-difference", "Show", "Show the difference (while held)", [B::key(Key::C)];
    IgnoreFactor: "ignore-factor", "Show", "Ignore factor and offset (toggle)", [B::shift(Key::Num1)];
    PauseReference: "pause-reference", "Show", "Pause the reference: hide the differences (toggle)", [B::shift(Key::P)];
    Plot: "plot", "Show", "Show or hide the 2D view", [B::key(Key::P)];
    OtherPane: "other-pane", "Show", "Split view: make the other pane the active one", [B::key(Key::F6)];
    ViewProperties: "view-properties", "Show", "Factor, offset, unit", [B::alt(Key::Enter)];
    MoreColumns: "more-columns", "Layout", "More columns", [B::key(Key::M)];
    FewerColumns: "fewer-columns", "Layout", "Fewer columns", [B::key(Key::W)];
    DefaultLayout: "default-layout", "Layout", "Back to 16 columns", [B::key(Key::Z)];
    NextWidth: "next-width", "Layout", "Next cell width", [B::Char('#'), B::key(Key::D)];
    SwapByteOrder: "swap-byte-order", "Layout", "Swap byte order", [B::key(Key::B)];
    DefineMap: "define-map", "Maps", "Define a map at the cursor", [B::key(Key::K)];
    PotentialNext: "potential-next", "Maps", "Next potential map (found, not yet checked)", [B::key(Key::F)];
    PotentialPrevious: "potential-previous", "Maps", "Previous potential map", [B::shift(Key::F)];
    FlagToCheck: "flag-to-check", "Maps", "Flag the map as to check (again: no flag)", [B::ctrl_shift(Key::T)];
    FlagDone: "flag-done", "Maps", "Flag the map as done (again: no flag)", [B::ctrl_shift(Key::D)];
    SelectionMode: "selection-mode", "Selection", "Next selection mode", [B::ctrl_shift(Key::M)];
    AddCell: "add-cell", "Selection", "Add the cursor's cell to the selection", [B::key(Key::Insert)];
    SelectScreen: "select-screen", "Selection", "Select what is on screen", [B::ctrl(Key::A)];
    ClearSelection: "clear-selection", "Selection", "Clear the selection", [B::key(Key::Delete)];
    RestoreSelection: "restore-selection", "Selection", "Bring back the last selection", [B::ctrl_shift(Key::R)];
    SelectChanges: "select-changes", "Selection", "Select changes", [B::alt_shift(Key::D)];
    AddChanges: "add-changes", "Selection", "Add changes to the selection", [B::all(Key::D)];
    DropIncreased: "drop-increased", "Selection", "Drop increased cells from the selection", [B::Key { key: Key::Plus, ctrl: true, shift: false, alt: true }, B::Key { key: Key::Equals, ctrl: true, shift: false, alt: true }];
    DropDecreased: "drop-decreased", "Selection", "Drop decreased cells from the selection", [B::Key { key: Key::Minus, ctrl: true, shift: false, alt: true }];
    DropUnchanged: "drop-unchanged", "Selection", "Drop unchanged cells from the selection", [B::Key { key: Key::Num0, ctrl: true, shift: false, alt: true }];
    SaveSelection: "save-selection", "Selection", "Save the selection", [B::ctrl(Key::W)];
    LoadSelection: "load-selection", "Selection", "Load a selection", [B::ctrl(Key::R)];
}

/// Grouped navigation and mouse gestures in the shortcut list.
const NAVIGATION: &[(&str, &str)] = &[
    ("Arrows  PageUp  PageDown  Home  End", "Move the cursor; with Shift, select"),
    ("Ctrl+↑  Ctrl+↓", "Scroll one row"),
    ("Ctrl+←  Ctrl+→", "Move where rows start"),
    ("Ctrl+PageUp  Ctrl+PageDown", "Move by a block"),
    ("Ctrl+Home  Ctrl+End", "Start, end of the file"),
    ("Alt+←  Alt+→", "Back, forward"),
    ("Ctrl+0–9", "Go to a numbered bookmark"),
    ("Ctrl+Shift+0–9", "Set or clear a numbered bookmark"),
    ("Enter", "Edit bytes in place (8-bit hex), or change the selection"),
    ("Esc", "Stop editing, clear the selection; stop comparing"),
    ("Ctrl+wheel  Alt+wheel", "Zoom the hex view in or out (Alt+wheel: a map's table too)"),
    ("Shift+wheel", "Step the selected values up or down, in the hex view or a map"),
    ("Wheel  Ctrl+wheel", "Over a map's 3D view: zoom, and draw it flatter or taller"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fixed {
    Copy,
    CopyHex,
    CopyArray,
    Paste,
    Map(bool),
    Note(bool),
    AddNote,
    NotesList,
    Bookmark,
    BookmarkStep(bool),
    BookmarksList,
    FollowPointer,
    LogicalAddresses,
}

/// The grid, the shortcut editor, saved overrides and Help all consult this list.
const FIXED: &[(&[Binding], Fixed, &str)] = &[
    (&[B::ctrl(Key::C)], Fixed::Copy, "Copy as tab-separated values"),
    (&[B::ctrl_shift(Key::C)], Fixed::CopyHex, "Copy as hex"),
    (&[B::ctrl_alt(Key::C)], Fixed::CopyArray, "Copy as a C array"),
    (&[B::ctrl(Key::V)], Fixed::Paste, "Paste, with a preview"),
    (&[B::alt(Key::ArrowDown)], Fixed::Map(true), "Next map"),
    (&[B::alt(Key::ArrowUp)], Fixed::Map(false), "Previous map"),
    (&[B::alt_shift(Key::ArrowDown)], Fixed::Note(true), "Next note"),
    (&[B::alt_shift(Key::ArrowUp)], Fixed::Note(false), "Previous note"),
    (&[B::ctrl_shift(Key::N)], Fixed::AddNote, "Add or edit a note"),
    (&[B::ctrl_shift(Key::L)], Fixed::NotesList, "Notes list"),
    (&[B::ctrl(Key::F2)], Fixed::Bookmark, "Set or clear a bookmark at the cursor"),
    (&[B::alt(Key::PageDown)], Fixed::BookmarkStep(true), "Next bookmark"),
    (&[B::alt(Key::PageUp)], Fixed::BookmarkStep(false), "Previous bookmark"),
    (&[B::ctrl_shift(Key::B)], Fixed::BookmarksList, "Bookmarks list"),
    (&[B::key(Key::F12), B::shift(Key::F12)], Fixed::FollowPointer, "Follow the pointer under the cursor"),
    (&[B::ctrl_shift(Key::A)], Fixed::LogicalAddresses, "Logical addresses or file offsets"),
];

/// The keys of a fixed shortcut, by what the shortcut list says it does.
/// Help pages name fixed keys this way, so that a page never types a key.
pub fn fixed_shortcut(what: &str) -> Option<String> {
    let listed = |bindings: &[Binding]| bindings.iter().map(|b| b.label()).collect::<Vec<_>>().join(", ");
    let navigation = NAVIGATION.iter().find(|(_, label)| *label == what).map(|(keys, _)| keys.to_string());
    navigation.or_else(|| FIXED.iter().find(|(_, _, label)| *label == what).map(|(bindings, _, _)| listed(bindings)))
}

fn fixed_binding(b: Binding) -> Option<(Fixed, &'static str)> {
    FIXED.iter().find(|(bindings, _, _)| bindings.contains(&b)).map(|&(_, action, label)| (action, label))
}

pub(crate) fn fixed_action(key: Key, m: Modifiers) -> Option<Fixed> {
    fixed_binding(Binding::Key { key, ctrl: m.command || m.ctrl, alt: m.alt, shift: m.shift }).map(|(action, _)| action)
}

/// The keys in use, and how far `+`/`-` and their large forms step.
#[derive(Clone, Debug, PartialEq)]
pub struct Keymap {
    keys: BTreeMap<Action, Vec<Binding>>,
    /// `+` / `-` step by this many of the shown unit.
    pub step: i64,
    /// `Ctrl++` / `Ctrl+-` step by this many (WinOLS's default is 100).
    pub big_step: i64,
}

pub const STEP: i64 = 1;
pub const BIG_STEP: i64 = 100;

impl Default for Keymap {
    fn default() -> Self {
        Self { keys: ACTIONS.iter().map(|&a| (a, a.defaults())).collect(), step: STEP, big_step: BIG_STEP }
    }
}

/// What the shortcuts of an imported settings file held that could not be used
/// as it stood (see [`Keymap::from_file`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skipped {
    /// Commands this build does not know.
    pub commands: usize,
    /// Keys that do not read, or that are fixed and cannot be bound.
    pub keys: usize,
    /// A key two commands wanted: the key, the command that keeps it and the one left without it.
    pub clashes: Vec<(Binding, Action, Action)>,
}

/// What a frame's events asked for.
#[derive(Default, Debug, PartialEq)]
pub struct Scan {
    /// Actions from key presses (not typed text), in order.
    pub keys: Vec<Action>,
    /// The text typed, less what a key press already used.
    pub text: String,
}

impl Keymap {
    pub fn bindings(&self, a: Action) -> &[Binding] {
        self.keys.get(&a).map_or(&[], Vec::as_slice)
    }

    /// The bindings as text: `Ctrl+Y, Ctrl+Shift+Z`; empty when unbound.
    pub fn shortcut(&self, a: Action) -> String {
        self.bindings(a).iter().map(|b| b.label()).collect::<Vec<_>>().join(", ")
    }

    /// The action already on this key, if any.
    pub fn holder(&self, b: Binding) -> Option<Action> {
        self.keys.iter().find(|(_, list)| list.iter().any(|x| x.same(b) || b.same(*x))).map(|(a, _)| *a)
    }

    /// Bind `a` to `b` alone. Refused if the key is fixed or does something else.
    pub fn set(&mut self, a: Action, b: Binding) -> Result<(), String> {
        if let Some(label) = b.fixed_label() {
            return Err(format!("{} is already “{label}” and cannot be rebound", b.label()));
        }
        if let Some(other) = self.holder(b).filter(|&o| o != a) {
            return Err(format!("{} is already “{}”", b.label(), other.label()));
        }
        if a.acts_while_held() && matches!(b, Binding::Char(_)) {
            return Err(format!(
                "This command lasts while its key is held, and {} cannot be: choose a letter, a digit or a function key",
                b.label()
            ));
        }
        self.keys.insert(a, vec![b]);
        Ok(())
    }

    /// `key` with these modifiers is a key of `a`, typed or not: for the
    /// commands that last as long as their key is down.
    pub fn is_key_of(&self, a: Action, key: Key, physical: Option<Key>, m: Modifiers) -> bool {
        self.bindings(a).iter().any(|b| b.matches(key, physical, m))
    }

    pub fn reset(&mut self, a: Action) -> Result<(), String> {
        for b in a.defaults() {
            if let Some(other) = self.holder(b).filter(|&o| o != a) {
                return Err(format!("{} is now “{}”: change that first", b.label(), other.label()));
            }
        }
        self.keys.insert(a, a.defaults());
        Ok(())
    }

    pub fn reset_all(&mut self) {
        self.keys = Keymap::default().keys;
    }

    pub fn is_default(&self, a: Action) -> bool {
        self.bindings(a) == a.defaults().as_slice()
    }

    /// The bindings that differ from the defaults, for the settings file.
    pub fn overrides(&self) -> BTreeMap<String, Vec<String>> {
        ACTIONS
            .iter()
            .filter(|a| !self.is_default(**a))
            .map(|a| (a.id().to_string(), self.bindings(*a).iter().map(|b| b.to_text()).collect()))
            .collect()
    }

    /// The defaults with saved changes on top. Unknown actions, unreadable
    /// keys and keys that would clash are dropped.
    pub fn with_overrides(saved: &BTreeMap<String, Vec<String>>) -> Keymap {
        let mut map = Keymap::default();
        // Free every changed action's keys first, so one change can take a key another gave up.
        for id in saved.keys() {
            if let Some(a) = Action::from_id(id) {
                map.keys.insert(a, Vec::new());
            }
        }
        for (id, list) in saved {
            let Some(a) = Action::from_id(id) else { continue };
            let mut kept = Vec::new();
            for b in list.iter().filter_map(|t| Binding::from_text(t)) {
                if !b.is_fixed() && map.holder(b).is_none() && !kept.contains(&b) {
                    kept.push(b);
                }
            }
            map.keys.insert(a, kept);
        }
        map
    }

    /// The defaults with the changes of an imported settings file on top, and
    /// what was skipped. Unlike [`Self::with_overrides`], the file's choice
    /// holds: a key it gives to a command is taken from a command that has it
    /// only by default. Of two commands in the file that want one key, the
    /// first keeps it.
    pub fn from_file(file: &BTreeMap<String, Vec<String>>) -> (Keymap, Skipped) {
        let mut map = Keymap::default();
        let mut skipped = Skipped::default();
        // Free every changed action's keys first, as the saved changes are read.
        for id in file.keys() {
            match Action::from_id(id) {
                Some(a) => {
                    map.keys.insert(a, Vec::new());
                }
                None => skipped.commands += 1,
            }
        }
        for (id, list) in file {
            let Some(a) = Action::from_id(id) else { continue };
            let mut kept: Vec<Binding> = Vec::new();
            for text in list {
                let Some(b) = Binding::from_text(text).filter(|b| !b.is_fixed()) else {
                    skipped.keys += 1;
                    continue;
                };
                if kept.iter().any(|k| k.same(b) || b.same(*k)) {
                    continue;
                }
                match map.holder(b) {
                    // An earlier command of the file has it.
                    Some(other) if file.contains_key(other.id()) => {
                        skipped.clashes.push((b, other, a));
                        continue;
                    }
                    Some(other) => {
                        map.keys.entry(other).or_default().retain(|x| !(x.same(b) || b.same(*x)));
                        skipped.clashes.push((b, a, other));
                    }
                    None => {}
                }
                kept.push(b);
            }
            map.keys.insert(a, kept);
        }
        (map, skipped)
    }

    /// The action bound to a pressed key (not typed text).
    pub fn key_action(&self, key: Key, physical: Option<Key>, m: Modifiers) -> Option<Action> {
        if bookmark_key(key, physical, m).is_some() {
            return None;
        }
        self.keys.iter().find(|(_, list)| list.iter().any(|b| !b.is_typed() && b.matches(key, physical, m))).map(|(a, _)| *a)
    }

    /// The action a typed character runs (case does not matter for letters).
    pub fn typed_action(&self, ch: char) -> Option<Action> {
        let as_key = key_for_char(ch).map(Binding::key);
        self.keys
            .iter()
            .find(|(_, list)| list.iter().any(|b| b.is_typed() && (*b == Binding::Char(ch) || Some(*b) == as_key)))
            .map(|(a, _)| *a)
    }

    /// Read a frame's events: key presses that run an action, and the text
    /// left once those have taken theirs.
    pub fn scan(&self, events: &[Event]) -> Scan {
        let mut out = Scan::default();
        let mut swallow = false;
        for e in events {
            match e {
                Event::Key { key, physical_key, pressed: true, modifiers, .. } => match self.key_action(*key, *physical_key, *modifiers) {
                    Some(a) => {
                        out.keys.push(a);
                        swallow = true;
                    }
                    None => swallow = false,
                },
                Event::Text(_) if swallow => swallow = false,
                Event::Text(t) => out.text.push_str(t),
                _ => {}
            }
        }
        out
    }

    /// As [`Self::scan`], also dropping text typed while Shift is held when
    /// Shift and that key run a command: the key event and its text can come
    /// in different frames.
    pub fn scan_input(&self, i: &egui::InputState) -> Scan {
        let mut scan = self.scan(&i.events);
        let m = i.modifiers;
        if m.shift && !(m.ctrl || m.command || m.alt) {
            scan.text.retain(|c| !self.shift_swallows(c));
        }
        scan
    }

    /// As [`Self::scan_input`], for a view where hex digits are being typed:
    /// Shift with A to F types the digit and runs no command, so "FF" can be
    /// typed with Shift held.
    pub fn scan_typing_hex(&self, i: &egui::InputState) -> Scan {
        let plain_shift = |m: &Modifiers| m.shift && !(m.ctrl || m.command || m.alt);
        let shift_digit = |e: &Event| matches!(e, Event::Key { key: Key::A | Key::B | Key::C | Key::D | Key::E | Key::F, pressed: true, modifiers, .. } if plain_shift(modifiers));
        let events: Vec<Event> = i.events.iter().filter(|e| !shift_digit(e)).cloned().collect();
        let mut scan = self.scan(&events);
        if plain_shift(&i.modifiers) {
            scan.text.retain(|c| c.is_ascii_hexdigit() || !self.shift_swallows(c));
        }
        scan
    }

    /// `c` is what Shift and a bound key type: its letter, or (on a US
    /// layout) the symbol over a bound digit, such as `!` for Shift+1.
    fn shift_swallows(&self, c: char) -> bool {
        const OVER_DIGITS: [char; 10] = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];
        let digit_key = OVER_DIGITS.iter().position(|&o| o == c).and_then(|d| Key::from_name(&d.to_string()));
        let keys = [key_for_char(c), digit_key];
        self.keys.values().flatten().any(|b| match *b {
            Binding::Key { key, shift: true, ctrl: false, alt: false } => keys.contains(&Some(key)),
            _ => false,
        })
    }

    /// How many times this frame asked for `a`: by key, and by typed text
    /// when `typed` and Ctrl is not held.
    pub fn count(&self, i: &egui::InputState, a: Action, typed: bool) -> usize {
        let scan = self.scan_input(i);
        let by_key = scan.keys.iter().filter(|x| **x == a).count();
        let by_text = if typed && !(i.modifiers.ctrl || i.modifiers.command) {
            scan.text.chars().filter(|c| self.typed_action(*c) == Some(a)).count()
        } else {
            0
        };
        by_key + by_text
    }

    /// Did this frame ask for `a`? Typed keys count only when no text field
    /// has the keyboard.
    pub fn pressed(&self, ctx: &egui::Context, a: Action) -> bool {
        let typing = ctx.text_edit_focused();
        ctx.input(|i| self.count(i, a, !typing) > 0)
    }

    /// The rows of the shortcut list: every bound action, then the fixed keys.
    pub fn shortcut_rows(&self) -> Vec<(String, String)> {
        let mut rows: Vec<(String, String)> =
            ACTIONS.iter().filter(|a| !self.bindings(**a).is_empty()).map(|a| (self.shortcut(*a), a.label().to_string())).collect();
        rows.extend(NAVIGATION.iter().map(|(k, w)| (k.to_string(), w.to_string())));
        rows.extend(
            FIXED.iter().map(|(bindings, _, label)| (bindings.iter().map(|b| b.label()).collect::<Vec<_>>().join(", "), label.to_string())),
        );
        rows
    }
}

fn id() -> egui::Id {
    egui::Id::unique("lt-keymap")
}

static DEFAULT: LazyLock<Arc<Keymap>> = LazyLock::new(|| Arc::new(Keymap::default()));

/// Make `map` the one in use in this context.
pub fn install(ctx: &egui::Context, map: Keymap) {
    ctx.data_mut(|d| d.insert_temp(id(), Arc::new(map)));
}

/// The table in use in this context: the defaults until one is installed.
/// Do not call from inside `ctx.input`.
pub fn get(ctx: &egui::Context) -> Arc<Keymap> {
    ctx.data(|d| d.get_temp::<Arc<Keymap>>(id())).unwrap_or_else(|| DEFAULT.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_event(key: Key, m: Modifiers) -> Event {
        Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: m }
    }

    #[test]
    fn the_defaults_are_appendix_c_and_do_not_clash() {
        let map = Keymap::default();
        for (i, a) in ACTIONS.iter().enumerate() {
            for b in map.bindings(*a) {
                assert!(!b.is_fixed(), "{a:?} on a fixed key");
                for other in &ACTIONS[i + 1..] {
                    assert!(map.bindings(*other).iter().all(|x| !x.same(*b) && !b.same(*x)), "{a:?} and {other:?} share {}", b.label());
                }
            }
            assert!(Action::from_id(a.id()) == Some(*a));
        }
        assert_eq!(map.shortcut(Action::Palette), "Ctrl+Shift+P");
        assert_eq!(map.shortcut(Action::Redo), "Ctrl+Y, Ctrl+Shift+Z");
        assert_eq!(map.shortcut(Action::NextWidth), "#, D");
    }

    #[test]
    fn fixed_grid_keys_match_help_and_cannot_be_assigned_or_restored() {
        let mut map = Keymap::default();
        let rows = map.shortcut_rows();
        for &(bindings, action, label) in FIXED {
            for &binding in bindings {
                let Binding::Key { key, ctrl, shift, alt } = binding else { panic!() };
                assert_eq!(fixed_action(key, Modifiers { command: ctrl, shift, alt, ..Default::default() }), Some(action));
                assert!(rows.iter().any(|(keys, title)| title == label && keys.split(", ").any(|k| k == binding.label())));
                let error = map.set(Action::SelectionMode, binding).unwrap_err();
                assert!(error.contains(label), "{error}");
                let saved = [(Action::SelectionMode.id().to_owned(), vec![binding.to_text()])].into();
                assert!(Keymap::with_overrides(&saved).holder(binding).is_none());
            }
        }
        assert_eq!(map, Keymap::default());
    }

    #[test]
    fn every_action_can_move_to_a_modified_or_typed_key_without_double_firing() {
        for &action in ACTIONS {
            let mut map = Keymap::default();
            map.set(action, Binding::ctrl(Key::H)).unwrap();
            let map = Keymap::with_overrides(&map.overrides());
            let scan = map.scan(&[key_event(Key::H, Modifiers::COMMAND), Event::Text("h".into())]);
            assert_eq!(scan, Scan { keys: vec![action], text: String::new() });
            let mut map = map;
            map.set(action, Binding::key(Key::H)).unwrap();
            let scan = map.scan(&[key_event(Key::H, Modifiers::NONE), Event::Text("h".into())]);
            assert!(scan.keys.is_empty());
            assert_eq!(scan.text.chars().filter_map(|c| map.typed_action(c)).collect::<Vec<_>>(), [action]);
        }
    }

    #[test]
    fn bindings_round_trip_as_text() {
        for a in ACTIONS {
            for b in a.defaults() {
                assert_eq!(Binding::from_text(&b.to_text()), Some(b), "{}", b.to_text());
            }
        }
        assert_eq!(Binding::from_text("Ctrl+Plus"), Some(Binding::ctrl(Key::Plus)));
        assert_eq!(Binding::from_text("%"), Some(Binding::Char('%')));
        assert_eq!(Binding::from_text("+"), Some(Binding::key(Key::Plus)));
        assert_eq!(Binding::from_text("Ctrl+Nonsense"), None);
    }

    #[test]
    fn keys_and_text_find_their_actions() {
        let map = Keymap::default();
        assert_eq!(map.key_action(Key::F3, None, Modifiers::SHIFT), Some(Action::FindPrevious));
        assert_eq!(map.key_action(Key::F3, None, Modifiers::NONE), Some(Action::FindNext));
        // Shift+1 arrives as "!" with the digit as the physical key.
        assert_eq!(map.key_action(Key::Exclamationmark, Some(Key::Num1), Modifiers::SHIFT), Some(Action::IgnoreFactor));
        // Ctrl++ needs Shift on some layouts.
        assert_eq!(map.key_action(Key::Plus, None, Modifiers::CTRL | Modifiers::SHIFT), Some(Action::StepUpLarge));
        // Typed keys do not act on their key event.
        assert_eq!(map.key_action(Key::E, None, Modifiers::NONE), None);
        assert_eq!(map.typed_action('e'), Some(Action::DiffFirst));
        assert_eq!(map.typed_action('E'), Some(Action::DiffFirst));
        assert_eq!(map.typed_action('%'), Some(Action::ChangePercent));
        assert_eq!(map.typed_action('#'), Some(Action::NextWidth));
        assert_eq!(map.typed_action('x'), None);
        // Shift+D runs its toggle and swallows the "D" it types.
        let scan = map.scan(&[
            key_event(Key::D, Modifiers::SHIFT),
            Event::Text("D".into()),
            key_event(Key::K, Modifiers::NONE),
            Event::Text("k".into()),
        ]);
        assert_eq!(scan, Scan { keys: vec![Action::ShowDifference], text: "k".into() });
    }

    #[test]
    fn a_conflict_is_refused_and_saved_changes_come_back() {
        let mut map = Keymap::default();
        assert!(map.set(Action::Find, Binding::ctrl(Key::G)).unwrap_err().contains("Go to an address"));
        assert!(map.set(Action::Find, Binding::key(Key::ArrowDown)).is_err());
        map.set(Action::Find, Binding::ctrl(Key::H)).unwrap();
        map.set(Action::DiffFirst, Binding::Char('§')).unwrap();
        assert_eq!(map.key_action(Key::H, None, Modifiers::CTRL), Some(Action::Find));
        assert_eq!(map.key_action(Key::F, None, Modifiers::CTRL), None);
        let saved = map.overrides();
        assert_eq!(saved.len(), 2);
        assert_eq!(Keymap::with_overrides(&saved), map);
        // A saved key that now clashes is dropped, not doubled.
        let clash: BTreeMap<String, Vec<String>> = [("find".to_string(), vec!["Ctrl+G".to_string(), "nonsense key".to_string()])].into();
        assert!(Keymap::with_overrides(&clash).bindings(Action::Find).is_empty());
        map.reset_all();
        assert_eq!(map, Keymap::default());
    }

    #[test]
    fn an_imported_file_keeps_its_keys_and_says_what_it_skipped() {
        let file: BTreeMap<String, Vec<String>> = [
            // Ctrl+G is Go to's by default: the file's choice holds and Go to is left without it.
            ("find", vec!["Ctrl+G", "Ctrl+H"]),
            ("no-such-command", vec!["Ctrl+K"]),
            // Ctrl+H went to Find earlier in the file, Ctrl+C is a fixed key, and the last is no key.
            ("undo", vec!["Ctrl+H", "Ctrl+C", "nonsense"]),
        ]
        .into_iter()
        .map(|(id, keys)| (id.to_string(), keys.into_iter().map(String::from).collect()))
        .collect();
        let (map, skipped) = Keymap::from_file(&file);
        assert_eq!((skipped.commands, skipped.keys), (1, 2));
        let (g, h) = (Binding::ctrl(Key::G), Binding::ctrl(Key::H));
        assert_eq!(skipped.clashes, [(g, Action::Find, Action::GoTo), (h, Action::Find, Action::Undo)]);
        assert_eq!(map.bindings(Action::Find), [g, h]);
        assert!(map.bindings(Action::GoTo).is_empty() && map.bindings(Action::Undo).is_empty());
        assert_eq!(map.bindings(Action::Redo), Action::Redo.defaults(), "the rest keep their defaults");
        // What is saved of it brings the same keys back at the next start.
        assert_eq!(Keymap::with_overrides(&map.overrides()), map);
    }
}
