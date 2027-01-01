//! The Windows 11 (Fluent) light look, as Office 365 has it: Segoe UI and
//! Consolas, a light grey band for the title bar and panels, white surfaces,
//! Fluent blue for focus and selection, small rounded corners and thin lines.
//! Icons come from Windows' own icon font, Segoe MDL2 Assets.
//!
//! Dark and high-contrast themes sit beside it (SPEC3 UX-4). Each theme has
//! its own chrome [`Palette`] and its own default [`Colours`]; the colours the
//! user has set ([`UserColours`]) go on top of whichever theme is in use.
//! The constants below are the light theme; code that paints its own chrome
//! reads [`pal`] instead, so it follows the theme.
//!
//! The fonts are read from the Windows fonts folder at start-up; where they are
//! missing (another system, a stripped install) egui's own fonts stay. The
//! icons then come from a small bundled font, LT Icons (MIT, built from
//! emoji-icon-font by packaging/fonts/build_icons.py), which has a glyph at
//! each Segoe MDL2 code point the app uses.
//!
//! Every character the editor's own text uses must be in a font that is built
//! in (Ubuntu-Light, Hack, Noto Emoji, emoji-icon-font, LT Icons), because
//! only Windows has the Windows fonts. Tests therefore get the built-in fonts
//! alone ([`apply_built_in_fonts`]), on Windows too.

use std::cell::Cell;
use std::collections::BTreeMap;

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, Visuals};

/// Fluent light colours.
pub const FACE: Color32 = Color32::from_rgb(243, 243, 243); // dialogs, panels
/// The title bar and ribbon tabs.
pub const BAND: Color32 = FACE;
/// The ribbon card and the main content.
pub const SURFACE: Color32 = Color32::WHITE;
pub const LINE: Color32 = Color32::from_rgb(224, 224, 224);
pub const INK: Color32 = Color32::from_rgb(36, 36, 36);
pub const MUTED: Color32 = Color32::from_rgb(97, 97, 97);
/// Flat (ribbon, title bar) buttons under the pointer and pressed.
pub const HOVER_FLAT: Color32 = Color32::from_rgb(233, 233, 233);
pub const PRESSED_FLAT: Color32 = Color32::from_rgb(219, 219, 219);
/// A ribbon toggle that is on.
pub const CHECKED: Color32 = Color32::from_rgb(207, 228, 250);
pub const ACTIVE_MAP: Color32 = Color32::from_rgb(222, 49, 56);
pub const CLOSE_RED: Color32 = Color32::from_rgb(196, 43, 28);
pub const FIELD: Color32 = Color32::WHITE;
pub const BORDER: Color32 = Color32::from_rgb(209, 209, 209);
pub const BUTTON: Color32 = Color32::WHITE;
pub const ACCENT: Color32 = Color32::from_rgb(15, 108, 189);
pub const HOVER: Color32 = Color32::from_rgb(245, 245, 245);
pub const PRESSED: Color32 = Color32::from_rgb(224, 224, 224);
pub const SELECT: Color32 = Color32::from_rgb(204, 232, 255);
pub const TEXT: Color32 = Color32::from_rgb(0, 0, 0);

/// Which look the app wears.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThemeKind {
    #[default]
    Light,
    Dark,
    HighContrast,
}

impl ThemeKind {
    pub const ALL: [ThemeKind; 3] = [ThemeKind::Light, ThemeKind::Dark, ThemeKind::HighContrast];

    pub fn label(self) -> &'static str {
        match self {
            ThemeKind::Light => "Light",
            ThemeKind::Dark => "Dark",
            ThemeKind::HighContrast => "High contrast",
        }
    }

    pub fn is_dark(self) -> bool {
        self != ThemeKind::Light
    }

    pub fn palette(self) -> Palette {
        match self {
            ThemeKind::Light => Palette::LIGHT,
            ThemeKind::Dark => Palette::DARK,
            ThemeKind::HighContrast => Palette::HIGH_CONTRAST,
        }
    }
}

/// The colours the app's own chrome (title bar, ribbon, backstage) and the
/// widgets are drawn in, one set per theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub kind: ThemeKind,
    /// Dialogs and panels.
    pub face: Color32,
    /// The title bar and ribbon tabs.
    pub band: Color32,
    /// The ribbon card and the main content.
    pub surface: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub muted: Color32,
    /// Flat (ribbon, title bar) buttons under the pointer and pressed.
    pub hover_flat: Color32,
    pub pressed_flat: Color32,
    /// A ribbon toggle that is on.
    pub checked: Color32,
    pub close_red: Color32,
    pub field: Color32,
    pub border: Color32,
    pub button: Color32,
    pub accent: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    pub select: Color32,
    pub text: Color32,
    /// The thin edge round the window when it is not maximised.
    pub edge: Color32,
    /// Text and icons on an accent-coloured fill (the backstage).
    pub on_accent: Color32,
}

impl Palette {
    /// Base for measurement traces and cell coverage in both applications.
    /// High contrast reserves yellow for the operating point and warnings.
    pub fn measurement(self) -> Color32 {
        if self.kind == ThemeKind::HighContrast { self.select } else { self.accent }
    }

    pub fn selection_ink(self) -> Color32 {
        if self.kind == ThemeKind::HighContrast { Color32::BLACK } else { self.ink }
    }

    pub fn warning(self) -> Color32 {
        match self.kind {
            ThemeKind::Light => Color32::from_rgb(138, 75, 0),
            ThemeKind::Dark => Color32::from_rgb(255, 189, 96),
            ThemeKind::HighContrast => Color32::YELLOW,
        }
    }

    pub fn success(self) -> Color32 {
        if self.kind.is_dark() { Color32::from_rgb(110, 226, 151) } else { Color32::from_rgb(18, 111, 48) }
    }

    pub const LIGHT: Palette = Palette {
        kind: ThemeKind::Light,
        face: FACE,
        band: BAND,
        surface: SURFACE,
        line: LINE,
        ink: INK,
        muted: MUTED,
        hover_flat: HOVER_FLAT,
        pressed_flat: PRESSED_FLAT,
        checked: CHECKED,
        close_red: CLOSE_RED,
        field: FIELD,
        border: BORDER,
        button: BUTTON,
        accent: ACCENT,
        hover: HOVER,
        pressed: PRESSED,
        select: SELECT,
        text: TEXT,
        edge: Color32::from_rgb(160, 160, 160),
        on_accent: Color32::WHITE,
    };
    /// Windows 11's dark look.
    pub const DARK: Palette = Palette {
        kind: ThemeKind::Dark,
        face: Color32::from_rgb(32, 32, 32),
        band: Color32::from_rgb(32, 32, 32),
        surface: Color32::from_rgb(43, 43, 43),
        line: Color32::from_rgb(61, 61, 61),
        ink: Color32::from_rgb(235, 235, 235),
        muted: Color32::from_rgb(170, 170, 170),
        hover_flat: Color32::from_rgb(55, 55, 55),
        pressed_flat: Color32::from_rgb(70, 70, 70),
        checked: Color32::from_rgb(30, 60, 92),
        close_red: CLOSE_RED,
        field: Color32::from_rgb(28, 28, 28),
        border: Color32::from_rgb(80, 80, 80),
        button: Color32::from_rgb(50, 50, 50),
        accent: Color32::from_rgb(96, 205, 255),
        hover: Color32::from_rgb(60, 60, 60),
        pressed: Color32::from_rgb(75, 75, 75),
        select: Color32::from_rgb(0, 80, 128),
        text: Color32::from_rgb(240, 240, 240),
        edge: Color32::from_rgb(80, 80, 80),
        on_accent: Color32::BLACK,
    };
    /// Black, white and yellow, with strong lines: Windows' high-contrast idea.
    pub const HIGH_CONTRAST: Palette = Palette {
        kind: ThemeKind::HighContrast,
        face: Color32::BLACK,
        band: Color32::BLACK,
        surface: Color32::BLACK,
        line: Color32::WHITE,
        ink: Color32::WHITE,
        muted: Color32::from_rgb(220, 220, 220),
        hover_flat: Color32::from_rgb(40, 40, 40),
        pressed_flat: Color32::from_rgb(70, 70, 70),
        checked: Color32::from_rgb(0, 60, 110),
        close_red: Color32::from_rgb(220, 30, 30),
        field: Color32::BLACK,
        border: Color32::WHITE,
        button: Color32::BLACK,
        accent: Color32::from_rgb(255, 255, 0),
        hover: Color32::from_rgb(40, 40, 40),
        pressed: Color32::from_rgb(70, 70, 70),
        select: Color32::from_rgb(26, 235, 255),
        text: Color32::WHITE,
        edge: Color32::WHITE,
        on_accent: Color32::BLACK,
    };
}

thread_local! {
    static CURRENT: Cell<Palette> = const { Cell::new(Palette::LIGHT) };
    static CHROME_SCALE: Cell<f32> = const { Cell::new(1.0) };
    static COLOURS: Cell<Colours> = const { Cell::new(Colours::LIGHT) };
}

/// The colour set in use (on this thread, as [`pal`]): the theme's colours
/// with the user's on top. For painting that has no hex view at hand to ask,
/// such as a map's cells and its 3D view.
pub fn colours() -> Colours {
    COLOURS.with(Cell::get)
}

/// Make `colours` the set in use on this thread.
pub fn set_colours(colours: Colours) {
    COLOURS.with(|c| c.set(colours));
}

/// How much larger or smaller than normal the user's text is (on this
/// thread, as [`pal`]): 1.0 at the normal size. The title bar, the ribbon and
/// the toolbars are drawn at this scale, so their small labels follow the
/// Text size setting. It stops at 0.8: below that their icons stop reading.
pub fn chrome_scale() -> f32 {
    CHROME_SCALE.with(Cell::get)
}

/// The palette of the theme in use (on this thread: the UI thread, or a test's).
pub fn pal() -> Palette {
    CURRENT.with(Cell::get)
}

/// The theme in use.
pub fn kind() -> ThemeKind {
    pal().kind
}

/// The colours the hex view, the plot and a map's cells paint with, which the
/// user can change (SPEC3 §5.9). Saved with the settings; exported and imported as JSON, one
/// `"name": "#RRGGBBAA"` entry per colour. An entry that is missing or cannot
/// be read takes the default, so an old or hand-edited file never fails to load.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colours {
    /// Changed bytes: their text, the mark under them, the overview ticks.
    pub changed: Color32,
    /// The outline round the cell being typed into.
    pub edit: Color32,
    /// Search hits.
    pub hit: Color32,
    /// Map values, and map axes.
    pub map: Color32,
    pub map_axis: Color32,
    /// The map being defined.
    pub map_preview: Color32,
    /// Potential maps (found by a detector, not yet checked): their values
    /// and axes in the hex view, and their mark in the map list.
    pub potential: Color32,
    /// The overview bar: data and code.
    pub data: Color32,
    pub code: Color32,
    /// The cell under the cursor, and the selection (drawn lighter).
    pub cursor: Color32,
    pub selection: Color32,
    /// Bytes a checksum block covers (drawn faint) and where its checksum is stored.
    pub coverage: Color32,
    /// The plot's trace.
    pub trace: Color32,
    /// The Overview window's picture: maps by cell width, likely maps,
    /// recognised maps, fill, code and random-looking bytes. Pixels holding
    /// changed bytes are drawn in a lighter shade of the same colour.
    pub ov_map8: Color32,
    pub ov_map16: Color32,
    pub ov_map32: Color32,
    pub ov_possible: Color32,
    pub ov_recognised: Color32,
    pub ov_empty: Color32,
    pub ov_code: Color32,
    pub ov_unknown: Color32,
    /// Comparing two files: a cell higher than the other side's, and lower
    /// (cell backgrounds in hex, fill between the curves in 2D). Drawn
    /// stronger the bigger the difference.
    pub higher: Color32,
    pub lower: Color32,
    /// The other side's curve in the 2D view.
    pub other_trace: Color32,
    /// Overview bar ticks for differences between the two sides.
    pub between: Color32,
    /// A map's cells coloured by value, and the hex view's value shading:
    /// five colours from the lowest value to the highest, blended in between.
    pub value_lowest: Color32,
    pub value_low: Color32,
    pub value_middle: Color32,
    pub value_high: Color32,
    pub value_highest: Color32,
    /// A map's cells coloured by change: raised and lowered from the
    /// original. Drawn stronger the bigger the change.
    pub raised: Color32,
    pub lowered: Color32,
}

/// Where along the scale the five value colours sit. The blue-to-red sweep
/// that earlier versions had fixed in the code turned its corners here, so
/// the default colours paint what it painted.
const VALUE_STOPS: [f32; 5] = [0.0, 8.0 / 33.0, 49.0 / 99.0, 74.0 / 99.0, 1.0];

/// How much of their light the value colours keep on a dark look, where the
/// text over them is light.
const DARK_VALUE: f32 = 0.55 / 0.95;

/// A ready-made choice of some of the colours, offered on the Colours page.
pub struct ReadySet {
    pub name: &'static str,
    /// Who it is for and what it changes, for the tooltip.
    pub about: &'static str,
    pub apply: fn(Colours) -> Colours,
}

/// Sets for colour-blind users. Each replaces the colours that tell values
/// and changes apart and leaves the rest: the value colours run from dark to
/// light, and the two colours of a pair differ in lightness as well as in hue.
pub const READY_SETS: &[ReadySet] = &[
    ReadySet {
        name: "Red-green",
        about: "For red-green colour blindness: orange for raised and higher, blue for lowered and lower, and value colours that run from dark to light. The other colours stay as they are",
        apply: Colours::red_green_safe,
    },
    ReadySet {
        name: "Blue-yellow",
        about: "For blue-yellow colour blindness: red for raised and higher, light blue for lowered and lower, and value colours that run from dark to light. The other colours stay as they are",
        apply: Colours::blue_yellow_safe,
    },
];

/// One entry of the scheme: its name in the JSON, its label in the window.
pub struct ColourSlot {
    pub key: &'static str,
    pub label: &'static str,
    pub get: fn(&Colours) -> Color32,
    pub get_mut: fn(&mut Colours) -> &mut Color32,
}

macro_rules! slots {
    ($($field:ident: $label:literal),* $(,)?) => {
        /// Every entry of the scheme, in the order the window shows them.
        pub const COLOUR_SLOTS: &[ColourSlot] = &[
            $(ColourSlot { key: stringify!($field), label: $label, get: |c| c.$field, get_mut: |c| &mut c.$field },)*
        ];
    };
}
slots! {
    changed: "Difference (changed bytes)",
    edit: "Editing a cell",
    hit: "Find hits",
    map: "Map values",
    map_axis: "Map axes",
    map_preview: "Map being defined",
    potential: "Potential maps (not yet checked)",
    data: "Overview: data",
    code: "Overview: code",
    cursor: "Cursor",
    selection: "Selection",
    coverage: "Checksum coverage",
    trace: "2D view trace",
    ov_map8: "Overview window: 8-bit maps",
    ov_map16: "Overview window: 16-bit maps",
    ov_map32: "Overview window: 32-bit maps",
    ov_possible: "Overview window: possible maps",
    ov_recognised: "Overview window: recognised maps",
    ov_empty: "Overview window: empty",
    ov_code: "Overview window: code",
    ov_unknown: "Overview window: unrecognised",
    higher: "Compare: higher than the other side",
    lower: "Compare: lower than the other side",
    other_trace: "Compare: the other side's curve",
    between: "Compare: differences between the sides",
    value_lowest: "Cells by value: lowest",
    value_low: "Cells by value: low",
    value_middle: "Cells by value: middle",
    value_high: "Cells by value: high",
    value_highest: "Cells by value: highest",
    raised: "Cells by change: raised",
    lowered: "Cells by change: lowered",
}

impl Colours {
    /// Today's colours on the light (Fluent) look.
    pub const LIGHT: Colours = Colours {
        changed: Color32::from_rgb(176, 50, 22),
        edit: Color32::from_rgb(255, 190, 60),
        hit: Color32::from_rgb(240, 200, 40),
        map: Color32::from_rgb(90, 150, 255),
        map_axis: Color32::from_rgb(190, 120, 255),
        map_preview: Color32::from_rgb(255, 160, 0),
        potential: Color32::from_rgb(220, 160, 20),
        data: Color32::from_rgb(160, 215, 200),
        code: Color32::from_rgb(190, 190, 225),
        cursor: SELECT,
        // A clear blue the values still read on; the old pale blue barely showed.
        selection: Color32::from_rgb(110, 170, 240),
        coverage: Color32::from_rgb(30, 150, 60),
        trace: TEXT,
        ov_map8: Color32::from_rgb(205, 55, 45),
        ov_map16: Color32::from_rgb(165, 55, 185),
        ov_map32: Color32::from_rgb(150, 90, 35),
        ov_possible: Color32::from_rgb(75, 165, 75),
        ov_recognised: Color32::from_rgb(105, 115, 215),
        ov_empty: Color32::from_rgb(150, 150, 150),
        ov_code: Color32::from_rgb(35, 130, 150),
        ov_unknown: Color32::from_rgb(180, 170, 50),
        higher: Color32::from_rgb(225, 60, 50),
        lower: Color32::from_rgb(40, 120, 230),
        other_trace: Color32::from_rgb(225, 170, 0),
        between: Color32::from_rgb(150, 60, 200),
        value_lowest: Color32::from_rgb(156, 161, 249),
        value_low: Color32::from_rgb(156, 249, 249),
        value_middle: Color32::from_rgb(156, 249, 156),
        value_high: Color32::from_rgb(249, 249, 156),
        value_highest: Color32::from_rgb(249, 156, 156),
        raised: Color32::from_rgb(214, 60, 50),
        lowered: Color32::from_rgb(40, 110, 220),
    };
    /// The same on the dark look.
    pub const DARK: Colours = Colours {
        changed: Color32::from_rgb(255, 128, 96),
        edit: Color32::from_rgb(255, 190, 60),
        hit: Color32::from_rgb(240, 200, 40),
        map: Color32::from_rgb(90, 150, 255),
        map_axis: Color32::from_rgb(190, 120, 255),
        map_preview: Color32::from_rgb(255, 160, 0),
        potential: Color32::from_rgb(230, 175, 40),
        data: Color32::from_rgb(40, 96, 88),
        code: Color32::from_rgb(70, 70, 110),
        cursor: Color32::from_rgb(0, 92, 128),
        selection: Color32::from_rgb(0, 92, 128),
        coverage: Color32::from_rgb(90, 205, 110),
        trace: Color32::from_rgb(220, 220, 220),
        ov_map8: Color32::from_rgb(205, 55, 45),
        ov_map16: Color32::from_rgb(165, 55, 185),
        ov_map32: Color32::from_rgb(150, 90, 35),
        ov_possible: Color32::from_rgb(75, 165, 75),
        ov_recognised: Color32::from_rgb(105, 115, 215),
        ov_empty: Color32::from_rgb(150, 150, 150),
        ov_code: Color32::from_rgb(35, 130, 150),
        ov_unknown: Color32::from_rgb(180, 170, 50),
        higher: Color32::from_rgb(225, 60, 50),
        lower: Color32::from_rgb(40, 120, 230),
        other_trace: Color32::from_rgb(225, 170, 0),
        between: Color32::from_rgb(150, 60, 200),
        value_lowest: Color32::from_rgb(156, 161, 249),
        value_low: Color32::from_rgb(156, 249, 249),
        value_middle: Color32::from_rgb(156, 249, 156),
        value_high: Color32::from_rgb(249, 249, 156),
        value_highest: Color32::from_rgb(249, 156, 156),
        raised: Color32::from_rgb(214, 60, 50),
        lowered: Color32::from_rgb(40, 110, 220),
    };

    /// Strong, saturated colours on black.
    pub const HIGH_CONTRAST: Colours = Colours {
        changed: Color32::from_rgb(255, 80, 80),
        edit: Color32::from_rgb(255, 255, 0),
        hit: Color32::from_rgb(255, 255, 0),
        map: Color32::from_rgb(0, 200, 255),
        map_axis: Color32::from_rgb(255, 0, 255),
        map_preview: Color32::from_rgb(255, 160, 0),
        potential: Color32::from_rgb(255, 210, 0),
        data: Color32::from_rgb(0, 160, 120),
        code: Color32::from_rgb(120, 120, 255),
        cursor: Color32::from_rgb(0, 110, 170),
        selection: Color32::from_rgb(26, 235, 255),
        coverage: Color32::from_rgb(0, 255, 0),
        trace: Color32::WHITE,
        ov_map8: Color32::from_rgb(255, 60, 60),
        ov_map16: Color32::from_rgb(255, 80, 255),
        ov_map32: Color32::from_rgb(255, 170, 60),
        ov_possible: Color32::from_rgb(60, 255, 60),
        ov_recognised: Color32::from_rgb(120, 150, 255),
        ov_empty: Color32::from_rgb(110, 110, 110),
        ov_code: Color32::from_rgb(0, 220, 230),
        ov_unknown: Color32::from_rgb(255, 255, 80),
        higher: Color32::from_rgb(255, 60, 60),
        lower: Color32::from_rgb(60, 170, 255),
        other_trace: Color32::from_rgb(255, 210, 0),
        between: Color32::from_rgb(255, 80, 255),
        value_lowest: Color32::from_rgb(156, 161, 249),
        value_low: Color32::from_rgb(156, 249, 249),
        value_middle: Color32::from_rgb(156, 249, 156),
        value_high: Color32::from_rgb(249, 249, 156),
        value_highest: Color32::from_rgb(249, 156, 156),
        raised: Color32::from_rgb(214, 60, 50),
        lowered: Color32::from_rgb(40, 110, 220),
    };

    /// The defaults a theme ships with.
    pub fn for_theme(kind: ThemeKind) -> Colours {
        match kind {
            ThemeKind::Light => Self::LIGHT,
            ThemeKind::Dark => Self::DARK,
            ThemeKind::HighContrast => Self::HIGH_CONTRAST,
        }
    }

    /// The tint of a cell by its value: `t` runs from 0 at the lowest value
    /// to 1 at the highest. Faint, so that the number reads on it; on a dark
    /// look the colours are dimmed as well, for the same reason.
    pub fn value_tint(&self, t: f32, dark: bool) -> Color32 {
        let stops = [self.value_lowest, self.value_low, self.value_middle, self.value_high, self.value_highest];
        let t = t.clamp(0.0, 1.0);
        let i = VALUE_STOPS.iter().rposition(|at| *at <= t).unwrap_or(0).min(stops.len() - 2);
        let part = (t - VALUE_STOPS[i]) / (VALUE_STOPS[i + 1] - VALUE_STOPS[i]);
        // Blended as light, which is how the old sweep ran between its corners.
        let (from, to) = (egui::Rgba::from(stops[i]).to_array(), egui::Rgba::from(stops[i + 1]).to_array());
        let [r, g, b, a]: [f32; 4] = std::array::from_fn(|k| from[k] + (to[k] - from[k]) * part);
        let dim = if dark { DARK_VALUE } else { 1.0 };
        let colour = Color32::from(egui::Rgba::from_rgba_premultiplied(r * dim, g * dim, b * dim, a));
        colour.gamma_multiply(if dark { 0.45 } else { 0.35 })
    }

    /// For red-green colour blindness: the viridis scale, and Okabe and Ito's
    /// orange against their blue.
    pub fn red_green_safe(self) -> Colours {
        let (orange, blue) = (Color32::from_rgb(230, 159, 0), Color32::from_rgb(0, 114, 178));
        Colours {
            value_lowest: Color32::from_rgb(68, 1, 84),
            value_low: Color32::from_rgb(59, 82, 139),
            value_middle: Color32::from_rgb(33, 145, 140),
            value_high: Color32::from_rgb(94, 201, 98),
            value_highest: Color32::from_rgb(253, 231, 37),
            raised: orange,
            lowered: blue,
            higher: orange,
            lower: blue,
            ..self
        }
    }

    /// For blue-yellow colour blindness: the magma scale from purple through
    /// red to pale orange, and a red against a light blue (Paul Tol's pair),
    /// which lie along the red-green axis that this sight keeps.
    pub fn blue_yellow_safe(self) -> Colours {
        let (red, light_blue) = (Color32::from_rgb(204, 51, 17), Color32::from_rgb(51, 187, 238));
        Colours {
            value_lowest: Color32::from_rgb(59, 15, 112),
            value_low: Color32::from_rgb(140, 41, 129),
            value_middle: Color32::from_rgb(222, 73, 104),
            value_high: Color32::from_rgb(254, 159, 109),
            value_highest: Color32::from_rgb(254, 207, 146),
            raised: red,
            lowered: light_blue,
            higher: red,
            lower: light_blue,
            ..self
        }
    }

    /// The scheme as JSON, one entry per colour.
    pub fn to_json(&self) -> serde_json::Value {
        let map = COLOUR_SLOTS.iter().map(|s| (s.key.to_string(), serde_json::Value::String(to_hex((s.get)(self))))).collect();
        serde_json::Value::Object(map)
    }

    /// Read a scheme; anything missing or unreadable keeps the light default.
    pub fn from_json(v: &serde_json::Value) -> Colours {
        Self::from_json_or(v, Self::LIGHT)
    }

    pub fn from_json_or(v: &serde_json::Value, mut base: Colours) -> Colours {
        for s in COLOUR_SLOTS {
            if let Some(c) = v.get(s.key).and_then(|e| e.as_str()).and_then(from_hex) {
                *(s.get_mut)(&mut base) = c;
            }
        }
        base
    }
}

impl Default for Colours {
    fn default() -> Self {
        Self::LIGHT
    }
}

impl serde::Serialize for Colours {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_json().serialize(s)
    }
}

impl<'de> serde::Deserialize<'de> for Colours {
    /// Never fails: whatever is there, readable entries are taken and the rest default.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d).unwrap_or(serde_json::Value::Null);
        Ok(Self::from_json(&v))
    }
}

/// The colours the user has set, by their name in the scheme. Whatever is not
/// here comes from the theme, so switching theme changes only those.
/// Saved as the same `"name": "#RRGGBB"` object as an exported scheme.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UserColours(pub BTreeMap<String, Color32>);

impl UserColours {
    /// The theme's defaults with the user's colours on top.
    pub fn over(&self, base: Colours) -> Colours {
        let mut c = base;
        for s in COLOUR_SLOTS {
            if let Some(v) = self.0.get(s.key) {
                *(s.get_mut)(&mut c) = *v;
            }
        }
        c
    }

    /// The colours in `now` that differ from the theme's `base`.
    pub fn from_diff(now: &Colours, base: &Colours) -> UserColours {
        UserColours(COLOUR_SLOTS.iter().filter(|s| (s.get)(now) != (s.get)(base)).map(|s| (s.key.to_string(), (s.get)(now))).collect())
    }
}

impl serde::Serialize for UserColours {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let map: serde_json::Map<String, serde_json::Value> =
            self.0.iter().map(|(k, v)| (k.clone(), serde_json::Value::String(to_hex(*v)))).collect();
        map.serialize(s)
    }
}

impl<'de> serde::Deserialize<'de> for UserColours {
    /// Never fails: unknown names and unreadable values are dropped.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d).unwrap_or(serde_json::Value::Null);
        Ok(UserColours(
            COLOUR_SLOTS
                .iter()
                .filter_map(|s| v.get(s.key).and_then(|e| e.as_str()).and_then(from_hex).map(|c| (s.key.to_string(), c)))
                .collect(),
        ))
    }
}

/// The lighter shade of an Overview colour, for pixels that hold changed bytes.
pub fn lighter(c: Color32) -> Color32 {
    c.lerp_to_gamma(Color32::WHITE, 0.5)
}

/// `#RRGGBB`, or `#RRGGBBAA` when not opaque.
pub fn to_hex(c: Color32) -> String {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    if a == 255 { format!("#{r:02X}{g:02X}{b:02X}") } else { format!("#{r:02X}{g:02X}{b:02X}{a:02X}") }
}

/// Reads `#RRGGBB` or `#RRGGBBAA` (the `#` optional, any case).
pub fn from_hex(s: &str) -> Option<Color32> {
    let h = s.trim().trim_start_matches('#');
    if !(h.len() == 6 || h.len() == 8) || !h.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    let a = if h.len() == 8 { byte(6)? } else { 255 };
    Some(Color32::from_rgba_unmultiplied(byte(0)?, byte(2)?, byte(4)?, a))
}

/// Apply the light look at the normal size to the whole app, fonts included.
pub fn apply(ctx: &egui::Context) {
    // This crate's own tests get the built-in fonts alone, like every other test.
    ctx.set_fonts(fonts(!cfg!(test)));
    apply_look(ctx, ThemeKind::Light, BODY_SIZE);
}

/// [`apply`] for a test: with the fonts that are built in and none of Windows'.
/// egui_kittest fails a test that draws a character no font has, so a symbol
/// that only a Windows font has fails on Windows as it would on macOS and Linux.
pub fn apply_built_in_fonts(ctx: &egui::Context) {
    ctx.set_fonts(fonts(false));
    apply_look(ctx, ThemeKind::Light, BODY_SIZE);
}

/// The body text size of the normal look, in points.
pub const BODY_SIZE: f32 = 13.5;

/// The subset of a settings file shared by both native windows.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Appearance {
    pub theme: ThemeKind,
    pub font_size: f32,
}

impl Default for Appearance {
    fn default() -> Self {
        Self { theme: ThemeKind::default(), font_size: BODY_SIZE }
    }
}

impl Appearance {
    pub fn apply(self, ctx: &egui::Context) {
        apply_look(ctx, self.theme, self.font_size);
    }
}

/// Use the same labels, order and sizing limits in both preference windows.
pub fn theme_picker(ui: &mut egui::Ui, current: &mut ThemeKind) -> bool {
    let before = *current;
    ui.strong("Theme");
    ui.horizontal_wrapped(|ui| {
        for kind in ThemeKind::ALL {
            ui.radio_value(current, kind, kind.label());
        }
    });
    *current != before
}

pub fn text_size(ui: &mut egui::Ui, size: &mut f32) -> bool {
    let label = ui.label("Text size");
    ui.add(egui::DragValue::new(size).range(9.0..=24.0).speed(0.1).fixed_decimals(1).suffix(" pt")).labelled_by(label.id).changed()
}

/// Wear a theme, with body text of `body` points (other text in proportion).
/// The fonts must already be set (see [`apply`]).
pub fn apply_look(ctx: &egui::Context, kind: ThemeKind, body: f32) {
    let p = kind.palette();
    CURRENT.with(|c| c.set(p));
    let k = if body.is_finite() { body.clamp(9.0, 24.0) / BODY_SIZE } else { 1.0 };
    CHROME_SCALE.with(|c| c.set(k.max(0.8)));
    // egui keeps a dark and a light style and, by default, follows the Windows
    // setting. Fix it on ours and put the look into both, so neither can win.
    ctx.set_theme(if kind.is_dark() { egui::ThemePreference::Dark } else { egui::ThemePreference::Light });
    ctx.all_styles_mut(|style| {
        style.visuals = visuals_for(&p);
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(11.0 * k)),
            (TextStyle::Body, FontId::proportional(BODY_SIZE * k)),
            (TextStyle::Button, FontId::proportional(BODY_SIZE * k)),
            (TextStyle::Heading, FontId::proportional(17.0 * k)),
            (TextStyle::Monospace, FontId::monospace(BODY_SIZE * k)),
        ]
        .into();
        let s = &mut style.spacing;
        s.item_spacing = egui::vec2(6.0, 4.0);
        s.button_padding = egui::vec2(8.0, 2.0);
        s.menu_margin = Margin::same(3);
        s.window_margin = Margin::same(8);
        s.interact_size = egui::vec2(24.0, 22.0 * k.max(1.0));
    });
}

/// The bundled icon font: a glyph at every Segoe MDL2 code point the app uses.
const LT_ICONS: &str = "LT Icons";
const LT_ICONS_TTF: &[u8] = include_bytes!("../../../packaging/fonts/lt-icons.ttf");
/// egui's name for its monospace font.
const HACK: &str = "Hack";

/// The fonts of the look: the built-in ones, with the Windows fonts in front
/// of them when `windows_fonts` is set and they are there.
fn fonts(windows_fonts: bool) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    // Ubuntu-Light has no arrows, triangles or filled circle, and Hack has.
    // Last in the list, it changes nothing that another font can draw.
    if fonts.font_data.contains_key(HACK) {
        fonts.families.entry(FontFamily::Proportional).or_default().push(HACK.into());
    }
    // Only Windows has these fonts: elsewhere no folder is looked in.
    let dir = (windows_fonts && cfg!(windows))
        .then(|| std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts"));
    let read = |file: &str| dir.as_ref().and_then(|d| std::fs::read(d.join(file)).ok());
    let mut add = |name: &str, file: &str, family: FontFamily| {
        if let Some(bytes) = read(file) {
            fonts.font_data.insert(name.into(), FontData::from_owned(bytes).into());
            // First choice; egui's own fonts stay behind it for any missing glyph.
            fonts.families.entry(family).or_default().insert(0, name.into());
        }
    };
    add("Segoe UI", "segoeui.ttf", FontFamily::Proportional);
    add("Consolas", "consola.ttf", FontFamily::Monospace);
    // Semibold for tab names and headings, and the Windows icon font.
    for (name, file) in [("Segoe UI Semibold", "seguisb.ttf"), ("Segoe MDL2 Assets", "segmdl2.ttf")] {
        if let Some(bytes) = read(file) {
            fonts.font_data.insert(name.into(), FontData::from_owned(bytes).into());
        }
    }
    let have = |n: &str| fonts.font_data.contains_key(n);
    let semibold = if have("Segoe UI Semibold") { vec!["Segoe UI Semibold".to_string()] } else { vec![] };
    let mut icons = if have("Segoe MDL2 Assets") { vec!["Segoe MDL2 Assets".to_string()] } else { vec![] };
    // The bundled icons, behind Segoe MDL2 Assets where that is installed.
    fonts.font_data.insert(LT_ICONS.into(), FontData::from_static(LT_ICONS_TTF).into());
    icons.push(LT_ICONS.into());
    // Arrows, ticks and the like that Segoe UI lacks, after it and before egui's.
    if let Some(bytes) = read("seguisym.ttf") {
        fonts.font_data.insert("Segoe UI Symbol".into(), FontData::from_owned(bytes).into());
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            let list = fonts.families.entry(family).or_default();
            list.insert(1.min(list.len()), "Segoe UI Symbol".into());
        }
    }
    // Include symbols such as ◀ and ▶ in semibold dialog actions as well.
    let proportional = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    fonts.families.insert(FontFamily::Name("semibold".into()), semibold.into_iter().chain(proportional.clone()).collect());
    fonts.families.insert(FontFamily::Name("icons".into()), icons.into_iter().chain(proportional).collect());
    fonts
}

#[cfg(test)]
pub fn visuals() -> Visuals {
    visuals_for(&Palette::LIGHT)
}

/// The widget look for a palette.
pub fn visuals_for(p: &Palette) -> Visuals {
    let dark = p.kind.is_dark();
    let high = p.kind == ThemeKind::HighContrast;
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    // Fluent's small rounding on controls, more on windows and menus.
    let square = CornerRadius::same(4);
    // Lines: thin and grey, or thick and white in high contrast.
    let (thin, quiet, hovered) = if high {
        (Stroke::new(1.5, p.border), Stroke::new(1.0, p.border), Stroke::new(2.0, p.accent))
    } else if dark {
        (Stroke::new(1.0, p.border), Stroke::new(1.0, p.line), Stroke::new(1.0, Color32::from_rgb(110, 110, 110)))
    } else {
        (Stroke::new(1.0, BORDER), Stroke::new(1.0, Color32::from_rgb(213, 213, 213)), Stroke::new(1.0, Color32::from_rgb(199, 199, 199)))
    };
    v.warn_fg_color = p.warning();
    v.weak_text_color = Some(p.muted);
    v.error_fg_color = if dark { Color32::from_rgb(255, 134, 126) } else { Color32::from_rgb(166, 36, 26) };
    v.panel_fill = p.face;
    v.window_fill = p.face;
    v.faint_bg_color = if dark { p.surface } else { Color32::from_rgb(246, 246, 246) };
    v.extreme_bg_color = p.field;
    v.text_edit_bg_color = Some(p.field);
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(6);
    v.window_stroke = if dark { thin } else { Stroke::new(1.0, Color32::from_rgb(200, 200, 200)) };
    let shadow = if dark { Color32::from_black_alpha(120) } else { Color32::from_black_alpha(40) };
    v.window_shadow = Shadow { offset: [0, 4], blur: 16, spread: 0, color: shadow };
    v.popup_shadow = Shadow { offset: [2, 2], blur: 6, spread: 0, color: shadow };
    v.selection.bg_fill = p.select;
    v.selection.stroke = Stroke::new(1.0, if high { Color32::BLACK } else { p.accent });
    v.hyperlink_color = p.accent;
    v.override_text_color = None;

    let w = &mut v.widgets;
    // Labels, separators, frames.
    w.noninteractive.bg_fill = p.face;
    w.noninteractive.weak_bg_fill = p.face;
    w.noninteractive.bg_stroke = quiet;
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = square;
    // Buttons and fields at rest: Windows' grey button with a grey border.
    w.inactive.bg_fill = p.field;
    w.inactive.weak_bg_fill = p.button;
    w.inactive.bg_stroke = thin;
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.corner_radius = square;
    w.inactive.expansion = 0.0;
    // Under the pointer: a shade darker, the border too.
    w.hovered.bg_fill = p.hover;
    w.hovered.weak_bg_fill = p.hover;
    w.hovered.bg_stroke = hovered;
    w.hovered.fg_stroke = Stroke::new(1.0, p.text);
    w.hovered.corner_radius = square;
    w.hovered.expansion = 0.0;
    // Pressed.
    w.active.bg_fill = p.pressed;
    w.active.weak_bg_fill = p.pressed;
    w.active.bg_stroke = Stroke::new(1.0, p.accent);
    w.active.fg_stroke = Stroke::new(1.0, p.text);
    w.active.corner_radius = square;
    w.active.expansion = 0.0;
    // Open menus and combo boxes.
    w.open.bg_fill = p.select;
    // egui shares this fill with the active window title and close glyph.
    // Use a quieter blue than a selected data cell, with legible title ink.
    w.open.weak_bg_fill = if high { p.checked } else { p.surface.lerp_to_gamma(p.select, 0.52) };
    w.open.bg_stroke = Stroke::new(1.0, p.accent);
    w.open.fg_stroke = Stroke::new(1.0, p.text);
    w.open.corner_radius = square;
    v
}

#[cfg(test)]
mod tests {
    #[test]
    fn foregrounds_remain_readable_in_every_theme() {
        use super::*;
        fn luminance(c: Color32) -> f32 {
            let [r, g, b, _] = egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        }
        for kind in ThemeKind::ALL {
            let p = kind.palette();
            let v = visuals_for(&p);
            for (ink, bg) in [
                (p.selection_ink(), p.select),
                (p.on_accent, p.accent),
                (p.ink, v.widgets.open.weak_bg_fill),
                (p.muted, p.face),
                (p.muted, p.surface),
                (p.ink, p.checked),
                (v.warn_fg_color, p.face),
                (v.error_fg_color, p.face),
                (p.success(), p.face),
                (Colours::for_theme(kind).changed, p.surface),
            ] {
                let (a, b) = (luminance(ink), luminance(bg));
                assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5, "{kind:?} {ink:?} on {bg:?}");
            }
        }
    }

    #[test]
    fn colours_round_trip_and_bad_entries_default() {
        use super::Colours;
        let mut c = Colours::LIGHT;
        c.hit = egui::Color32::from_rgba_unmultiplied(1, 2, 3, 128);
        let back: Colours = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
        // A bad entry, a missing one, and an unknown one: the rest is kept.
        let v = serde_json::json!({ "hit": "#0A0B0C", "changed": "red", "nonsense": 4 });
        let got = Colours::from_json(&v);
        assert_eq!(got.hit, egui::Color32::from_rgb(10, 11, 12));
        assert_eq!(got.changed, Colours::LIGHT.changed);
        assert_eq!(got.map, Colours::LIGHT.map);
        // Not even an object.
        let got: Colours = serde_json::from_str("[1,2]").unwrap();
        assert_eq!(got, Colours::LIGHT);
        assert_ne!(Colours::for_theme(super::ThemeKind::Dark), Colours::for_theme(super::ThemeKind::Light));
    }

    #[test]
    fn user_colours_sit_on_whichever_theme() {
        use super::{Colours, ThemeKind, UserColours};
        use egui::Color32;
        let mut now = Colours::for_theme(ThemeKind::Light);
        now.hit = Color32::from_rgb(1, 2, 3);
        let mine = UserColours::from_diff(&now, &Colours::LIGHT);
        assert_eq!(mine.0.len(), 1);
        // On the dark theme, the user's hit colour stays and the rest go dark.
        let dark = mine.over(Colours::for_theme(ThemeKind::Dark));
        assert_eq!(dark.hit, Color32::from_rgb(1, 2, 3));
        assert_eq!(dark.cursor, Colours::DARK.cursor);
        let back: UserColours = serde_json::from_str(&serde_json::to_string(&mine).unwrap()).unwrap();
        assert_eq!(back, mine);
        let junk: UserColours = serde_json::from_str(r##"{"hit":"red","nonsense":"#000000","map":"#010101"}"##).unwrap();
        assert_eq!(junk.0.keys().collect::<Vec<_>>(), ["map"]);
        assert_ne!(Colours::for_theme(ThemeKind::HighContrast), Colours::LIGHT);
    }

    #[test]
    fn colours_saved_before_the_cell_colours_load_and_paint_as_before() {
        use super::{Colours, ThemeKind, UserColours};
        use egui::Color32;
        // An exported scheme, and the settings' own colours, as an earlier version wrote them.
        let old = serde_json::json!({ "changed": "#010203", "higher": "#E13C32", "between": "#963CC8" });
        assert_eq!(Colours::from_json(&old), Colours { changed: Color32::from_rgb(1, 2, 3), ..Colours::LIGHT });
        let mine: UserColours = serde_json::from_value(old).unwrap();
        for kind in ThemeKind::ALL {
            let c = mine.over(Colours::for_theme(kind));
            assert_eq!(c.changed, Color32::from_rgb(1, 2, 3));
            assert_eq!((c.raised, c.lowered), (Color32::from_rgb(214, 60, 50), Color32::from_rgb(40, 110, 220)));
            // The sweep from blue to red that used to be fixed in the code.
            let dark = kind.is_dark();
            for step in 0..=200 {
                let t = step as f32 / 200.0;
                let was: Color32 = egui::ecolor::Hsva::new((1.0 - t) * 0.66, 0.65, if dark { 0.55 } else { 0.95 }, 1.0).into();
                let was = was.gamma_multiply(if dark { 0.45 } else { 0.35 });
                let now = c.value_tint(t, dark);
                let apart = was.to_array().iter().zip(now.to_array()).map(|(a, b)| a.abs_diff(b)).max();
                assert!(apart <= Some(1), "{kind:?} at {t}: {was:?} is now {now:?}");
            }
        }
    }

    #[test]
    fn the_ready_sets_tell_their_colours_apart_by_lightness() {
        use super::{COLOUR_SLOTS, Colours, READY_SETS};
        let light = |c: egui::Color32| {
            let [r, g, b, _] = egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        for set in READY_SETS {
            let c = (set.apply)(Colours::LIGHT);
            let scale = [c.value_lowest, c.value_low, c.value_middle, c.value_high, c.value_highest].map(light);
            assert!(scale.windows(2).all(|w| w[1] > w[0] * 1.3), "{}: {scale:?}", set.name);
            for (a, b) in [(c.raised, c.lowered), (c.higher, c.lower)] {
                let (a, b) = (light(a), light(b));
                assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 2.0, "{}: {a} and {b}", set.name);
            }
            // Only those colours change, and choosing a set twice changes nothing more.
            let changed: Vec<&str> = COLOUR_SLOTS.iter().filter(|s| (s.get)(&c) != (s.get)(&Colours::LIGHT)).map(|s| s.key).collect();
            let cells = ["value_lowest", "value_low", "value_middle", "value_high", "value_highest", "raised", "lowered"];
            assert_eq!(changed, [&["higher", "lower"][..], &cells[..]].concat(), "{}", set.name);
            assert_eq!((set.apply)(c), c);
        }
    }

    #[test]
    fn every_icon_has_a_glyph_without_the_windows_fonts() {
        // The bundled font alone, as on macOS and Linux, covers each icon the
        // ribbon, the title bar and the map list draw.
        use egui::{FontData, FontDefinitions, FontFamily, FontId};
        assert!(super::fonts(true).families[&FontFamily::Name("icons".into())].iter().any(|f| f == super::LT_ICONS));
        let mut defs = FontDefinitions::default();
        defs.font_data.insert(super::LT_ICONS.into(), FontData::from_static(super::LT_ICONS_TTF).into());
        defs.families.insert(FontFamily::Name("only-bundled".into()), vec![super::LT_ICONS.into()]);
        let ctx = egui::Context::default();
        ctx.set_fonts(defs);
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        let id = FontId::new(14.0, FontFamily::Name("only-bundled".into()));
        for c in [
            '\u{E70D}', '\u{E70E}', '\u{E70F}', '\u{E710}', '\u{E713}', '\u{E71C}', '\u{E71F}', '\u{E721}', '\u{E72A}', '\u{E72B}',
            '\u{E73E}', '\u{E74E}', '\u{E765}', '\u{E7A6}', '\u{E7A7}', '\u{E7B8}', '\u{E7E8}', '\u{E80A}', '\u{E81C}', '\u{E838}',
            '\u{E895}', '\u{E8A3}', '\u{E8A5}', '\u{E8AD}', '\u{E8B7}', '\u{E8BB}', '\u{E8E5}', '\u{E8EF}', '\u{E8F1}', '\u{E8F4}',
            '\u{E921}', '\u{E922}', '\u{E923}', '\u{E946}', '\u{E96E}', '\u{E970}', '\u{E9D2}', '\u{E9D9}', '\u{EA37}', '\u{F0E2}',
            '\u{E804}', '\u{E945}', '\u{E950}', '\u{E77B}', '\u{E896}', '\u{E723}', '\u{E70B}', '\u{E7BA}', '\u{E74D}', '\u{E78B}',
            '\u{E72C}', '\u{E787}', '\u{E738}',
        ] {
            assert!(ctx.fonts_mut(|f| f.has_glyph(&id, c)), "no glyph for U+{:04X}", c as u32);
        }
    }

    #[test]
    fn the_built_in_fonts_draw_the_symbols_of_the_editors_own_text() {
        // What a test, macOS and Linux have: no font from the Windows folder.
        use egui::{FontFamily, FontId};
        let fonts = super::fonts(false);
        assert!(!fonts.font_data.keys().any(|name| name.starts_with("Segoe") || name == "Consolas"), "{:?}", fonts.font_data.keys());
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts);
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        for family in
            [FontFamily::Proportional, FontFamily::Monospace, FontFamily::Name("semibold".into()), FontFamily::Name("icons".into())]
        {
            let id = FontId::new(14.0, family);
            for c in "→←↑↓↔▶◀▲▼▸●⚙✔✖⌘·…—×−Δ°µ≤≥≠≈".chars() {
                assert!(ctx.fonts_mut(|f| f.has_glyph(&id, c)), "no glyph for {c} (U+{:04X}) in {:?}", c as u32, id.family);
            }
        }
    }

    #[test]
    fn the_look_is_light_with_windows_blue() {
        let v = super::visuals();
        assert!(!v.dark_mode);
        assert_eq!(v.panel_fill, super::FACE);
        assert_eq!(v.selection.stroke.color, super::ACCENT);
    }

    #[test]
    fn the_look_applies_and_a_menu_opens_with_it() {
        use egui_kittest::kittest::Queryable;
        let mut h = egui_kittest::Harness::builder().with_size([400.0, 300.0]).build_ui_state(
            |ui, picked: &mut bool| {
                egui::MenuBar::new().ui(ui, |ui| {
                    ui.menu_button("File", |ui| {
                        if ui.add(egui::Button::new("Exit").shortcut_text("Alt+F4")).clicked() {
                            *picked = true;
                        }
                    });
                });
            },
            false,
        );
        super::apply(&h.ctx);
        h.run();
        // Whatever theme the system asks for, the look is the one in use.
        assert_eq!(h.ctx.global_style().visuals.panel_fill, super::FACE);
        assert_eq!(h.ctx.style_of(egui::Theme::Dark).visuals.panel_fill, super::FACE);
        h.get_by_label("File").click();
        h.run();
        h.get_by_label_contains("Exit").click();
        h.run();
        assert!(*h.state());
    }
}
