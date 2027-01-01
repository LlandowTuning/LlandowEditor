//! The map list's filter buttons, as in WinOLS's map selection: by content
//! (only 0, all values identical, values compared with a number), by changes
//! against the original, by comment, by shape, and duplicate definitions.
//! They combine with the text filter. Off shows everything again.

use std::collections::{HashMap, HashSet};

use crate::maps_ui::list::MapIndex;
use le_core::Image;
use le_core::maps::{MapDef, Pack, Shape};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Content {
    #[default]
    All,
    OnlyZero,
    NotOnlyZero,
    /// Every value passes the comparison.
    AllMatch,
    /// At least one value passes it.
    SomeMatch,
    AllIdentical,
    NotAllIdentical,
}

impl Content {
    pub fn label(self) -> &'static str {
        match self {
            Content::All => "Content: all",
            Content::OnlyZero => "Content: only 0",
            Content::NotOnlyZero => "Content: not only 0",
            Content::AllMatch => "Content: all values …",
            Content::SomeMatch => "Content: some values …",
            Content::AllIdentical => "Content: all values identical",
            Content::NotAllIdentical => "Content: not all values identical",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Op {
    #[default]
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// From the first number to the second, both included.
    Between,
}

impl Op {
    pub const ALL: [Op; 7] = [Op::Eq, Op::Ne, Op::Lt, Op::Le, Op::Gt, Op::Ge, Op::Between];

    pub fn label(self) -> &'static str {
        match self {
            Op::Eq => "=",
            Op::Ne => "≠",
            Op::Lt => "<",
            Op::Le => "≤",
            Op::Gt => ">",
            Op::Ge => "≥",
            Op::Between => "from … to",
        }
    }

    fn test(self, v: f64, a: f64, b: f64) -> bool {
        // Values shown through a factor: compare with a small tolerance.
        let eq = |x: f64, y: f64| (x - y).abs() <= 1e-9_f64.max(y.abs() * 1e-9);
        match self {
            Op::Eq => eq(v, a),
            Op::Ne => !eq(v, a),
            Op::Lt => v < a && !eq(v, a),
            Op::Le => v <= a || eq(v, a),
            Op::Gt => v > a && !eq(v, a),
            Op::Ge => v >= a || eq(v, a),
            Op::Between => (v >= a.min(b) || eq(v, a.min(b))) && (v <= a.max(b) || eq(v, a.max(b))),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Changes {
    #[default]
    All,
    OnlyChanged,
    OnlyUnchanged,
    Unsaved,
    FromOriginal,
}

impl Changes {
    pub fn label(self) -> &'static str {
        match self {
            Changes::All => "Changes: all maps",
            Changes::OnlyChanged => "Changed from reference",
            Changes::OnlyUnchanged => "Unchanged from reference",
            Changes::Unsaved => "Unsaved in this version",
            Changes::FromOriginal => "Changed from Original",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Comment {
    #[default]
    All,
    With,
    Without,
}

impl Comment {
    pub fn label(self) -> &'static str {
        match self {
            Comment::All => "Comment: all maps",
            Comment::With => "Comment: only with a comment",
            Comment::Without => "Comment: only without a comment",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Duplicates {
    #[default]
    ShowAll,
    /// Hide the second and later maps at the same place with the same size.
    Hide,
    /// Only maps that have such a twin.
    Only,
}

impl Duplicates {
    pub fn label(self) -> &'static str {
        match self {
            Duplicates::ShowAll => "Duplicates: show everything",
            Duplicates::Hide => "Duplicates: hide",
            Duplicates::Only => "Duplicates: only duplicates",
        }
    }
}

/// Potential maps (found by a detector, not yet checked) or the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Checked {
    #[default]
    All,
    /// Only potential maps: the ones still to confirm or dismiss.
    Potential,
    /// Only maps that are not potential.
    Confirmed,
}

impl Checked {
    pub fn label(self) -> &'static str {
        match self {
            Checked::All => "Potential: all",
            Checked::Potential => "Potential: only potential maps",
            Checked::Confirmed => "Potential: hide potential maps",
        }
    }
}

/// The flag the user gave a map in the project (`maps_ui::flags`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Flagged {
    #[default]
    All,
    /// Only maps flagged "to check".
    ToCheck,
    /// Every map not flagged "done": those to check and those without a flag.
    NotDone,
}

impl Flagged {
    pub fn label(self) -> &'static str {
        match self {
            Flagged::All => "Flags: all",
            Flagged::ToCheck => "Flags: to check only",
            Flagged::NotDone => "Flags: not done",
        }
    }

    /// A map with this flag is shown.
    pub fn keeps(self, flag: Option<le_core::project::map_flags::Flag>) -> bool {
        use le_core::project::map_flags::Flag;
        match self {
            Flagged::All => true,
            Flagged::ToCheck => flag == Some(Flag::ToCheck),
            Flagged::NotDone => flag != Some(Flag::Done),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ShapeFilter {
    #[default]
    All,
    Values,
    Curves,
    Tables,
}

impl ShapeFilter {
    pub fn label(self) -> &'static str {
        match self {
            ShapeFilter::All => "Shape: all",
            ShapeFilter::Values => "Shape: single values",
            ShapeFilter::Curves => "Shape: curves",
            ShapeFilter::Tables => "Shape: tables",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Filter {
    pub content: Content,
    pub op: Op,
    /// The comparison's numbers as typed.
    pub a: String,
    pub b: String,
    pub changes: Changes,
    pub comment: Comment,
    pub duplicates: Duplicates,
    pub shape: ShapeFilter,
    pub checked: Checked,
    /// Applied by the list's cache, which holds the project's flags: not by [`Filter::hidden_against`].
    pub flag: Flagged,
}

impl Filter {
    pub fn is_off(&self) -> bool {
        self.content == Content::All
            && self.changes == Changes::All
            && self.comment == Comment::All
            && self.duplicates == Duplicates::ShowAll
            && self.shape == ShapeFilter::All
            && self.checked == Checked::All
            && self.flag == Flagged::All
    }

    /// How many of the filters are on, for the button's badge.
    pub fn count_on(&self) -> usize {
        [
            self.content != Content::All,
            self.changes != Changes::All,
            self.comment != Comment::All,
            self.duplicates != Duplicates::ShowAll,
            self.shape != ShapeFilter::All,
            self.checked != Checked::All,
            self.flag != Flagged::All,
        ]
        .iter()
        .filter(|b| **b)
        .count()
    }

    /// The maps hidden by this filter in the current pack list.
    #[cfg(test)]
    pub fn hidden(&self, packs: &[(&Pack, bool)], image: &Image) -> HashSet<MapIndex> {
        self.hidden_against(packs, image, None, None)
    }

    pub fn hidden_against(
        &self,
        packs: &[(&Pack, bool)],
        image: &Image,
        baseline: Option<&[u8]>,
        element: Option<&str>,
    ) -> HashSet<MapIndex> {
        let mut hidden = HashSet::new();
        if self.is_off() {
            return hidden;
        }
        // Duplicates: maps of the same element at the same address with the
        // same size and storage, across the switched-on packs, in list order.
        let mut seen: HashMap<(String, u64, u32, u32, String), usize> = HashMap::new();
        let key = |m: &MapDef| (m.element_id.clone(), m.address, m.columns, m.rows, format!("{:?}", m.storage));
        if self.duplicates == Duplicates::Only {
            for (pack, _) in packs {
                for m in &pack.maps {
                    *seen.entry(key(m)).or_default() += 1;
                }
            }
        }
        let mut first: HashSet<(String, u64, u32, u32, String)> = HashSet::new();
        let a = self.a.trim().replace(',', ".").parse::<f64>().ok();
        let b = self.b.trim().replace(',', ".").parse::<f64>().ok();
        for (pi, (pack, _)) in packs.iter().enumerate() {
            for (mi, m) in pack.maps.iter().enumerate() {
                // Other memories can contain maps at the same offsets.
                // Do not read those maps or count them in the hidden badge.
                if element.is_some_and(|id| m.element_id != id) {
                    continue;
                }
                let keep = match self.duplicates {
                    Duplicates::ShowAll => true,
                    Duplicates::Hide => first.insert(key(m)),
                    Duplicates::Only => seen.get(&key(m)).is_some_and(|n| *n > 1),
                } && self.keeps(m, image, baseline, a, b);
                if !keep {
                    hidden.insert((pi, mi));
                }
            }
        }
        hidden
    }

    fn keeps(&self, m: &MapDef, image: &Image, baseline: Option<&[u8]>, a: Option<f64>, b: Option<f64>) -> bool {
        let checked_ok = match self.checked {
            Checked::All => true,
            Checked::Potential => m.potential,
            Checked::Confirmed => !m.potential,
        };
        if !checked_ok {
            return false;
        }
        let shape_ok = match self.shape {
            ShapeFilter::All => true,
            ShapeFilter::Values => m.shape() == Shape::Value,
            ShapeFilter::Curves => m.shape() == Shape::Curve,
            ShapeFilter::Tables => m.shape() == Shape::Table,
        };
        if !shape_ok {
            return false;
        }
        let comment_ok = match self.comment {
            Comment::All => true,
            Comment::With => !m.comment.trim().is_empty(),
            Comment::Without => m.comment.trim().is_empty(),
        };
        if !comment_ok {
            return false;
        }
        let changed = match self.changes {
            Changes::All => true,
            Changes::OnlyChanged => m.is_changed(image),
            Changes::OnlyUnchanged => !m.is_changed(image),
            Changes::Unsaved | Changes::FromOriginal => baseline.is_some_and(|saved| m.is_changed_from(image, saved)),
        };
        if !changed {
            return false;
        }
        let (rows, cols) = (m.rows as usize, m.columns as usize);
        let cells = || (0..rows).flat_map(move |r| (0..cols).map(move |c| (r, c)));
        match self.content {
            Content::All => true,
            Content::OnlyZero => cells().all(|(r, c)| m.raw_at(image, r, c) == Some(0)),
            Content::NotOnlyZero => !cells().all(|(r, c)| m.raw_at(image, r, c) == Some(0)),
            Content::AllIdentical | Content::NotAllIdentical => {
                let first = m.raw_at(image, 0, 0);
                let same = cells().all(|(r, c)| m.raw_at(image, r, c) == first);
                same == (self.content == Content::AllIdentical)
            }
            Content::AllMatch | Content::SomeMatch => {
                // An unfinished comparison hides nothing.
                let Some(a) = a else { return true };
                let b = b.unwrap_or(a);
                let pass = |(r, c): (usize, usize)| m.value_at(image, r, c).is_some_and(|v| self.op.test(v, a, b));
                if self.content == Content::AllMatch { cells().all(pass) } else { cells().any(pass) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::DataMode;
    use le_core::maps::Origin;

    fn image() -> Image {
        let mut data = vec![0u8; 0x400];
        data[0x110..0x114].copy_from_slice(&[5, 5, 5, 5]);
        data[0x120..0x124].copy_from_slice(&[1, 2, 3, 4]);
        Image::new(data)
    }

    fn pack() -> Pack {
        let mut p = Pack::new("P", Origin::User);
        let zero = MapDef::new("zero", "e", 0x100, 4, 1, DataMode::U8);
        let same = MapDef::new("same", "e", 0x110, 4, 1, DataMode::U8);
        let mut ramp = MapDef::new("ramp", "e", 0x120, 2, 2, DataMode::U8);
        ramp.comment = "check".into();
        let twin = MapDef::new("twin", "e", 0x120, 2, 2, DataMode::U8);
        p.maps = vec![zero, same, ramp, twin];
        p
    }

    fn shown(f: &Filter) -> Vec<String> {
        let p = pack();
        let hidden = f.hidden(&[(&p, true)], &image());
        p.maps.iter().enumerate().filter(|(mi, _)| !hidden.contains(&(0, *mi))).map(|(_, m)| m.name.clone()).collect()
    }

    #[test]
    fn content_filters_pick_the_right_maps() {
        let mut f = Filter::default();
        assert_eq!(shown(&f).len(), 4);
        f.content = Content::OnlyZero;
        assert_eq!(shown(&f), ["zero"]);
        f.content = Content::NotOnlyZero;
        assert_eq!(shown(&f), ["same", "ramp", "twin"]);
        f.content = Content::AllIdentical;
        assert_eq!(shown(&f), ["zero", "same"]);
        f.content = Content::NotAllIdentical;
        assert_eq!(shown(&f), ["ramp", "twin"]);
        f.content = Content::SomeMatch;
        f.op = Op::Gt;
        f.a = "3".into();
        assert_eq!(shown(&f), ["same", "ramp", "twin"]);
        f.content = Content::AllMatch;
        f.op = Op::Between;
        f.a = "1".into();
        f.b = "4".into();
        assert_eq!(shown(&f), ["ramp", "twin"]);
        f.a.clear();
        assert_eq!(shown(&f).len(), 4, "an unfinished comparison hides nothing");
    }

    #[test]
    fn the_potential_filter() {
        let img = Image::new(vec![0u8; 0x100]);
        let mut p = Pack::new("P", Origin::Scan);
        let mut a = MapDef::new("a", "e1", 0x10, 2, 1, DataMode::U8);
        a.potential = true;
        let b = MapDef::new("b", "e1", 0x20, 2, 1, DataMode::U8);
        p.maps = vec![a.clone(), b.clone()];
        let packs = [(&p, true)];
        let f = Filter { checked: Checked::Potential, ..Filter::default() };
        assert!(!f.is_off() && f.count_on() == 1);
        assert_eq!(f.hidden(&packs, &img), HashSet::from([(0, 1)]));
        let f = Filter { checked: Checked::Confirmed, ..Filter::default() };
        assert_eq!(f.hidden(&packs, &img), HashSet::from([(0, 0)]));
    }

    #[test]
    fn comment_shape_and_duplicate_filters() {
        let mut f = Filter { comment: Comment::With, ..Filter::default() };
        assert_eq!(shown(&f), ["ramp"]);
        f = Filter { shape: ShapeFilter::Tables, ..Filter::default() };
        assert_eq!(shown(&f), ["ramp", "twin"]);
        f = Filter { duplicates: Duplicates::Hide, ..Filter::default() };
        assert_eq!(shown(&f), ["zero", "same", "ramp"]);
        f = Filter { duplicates: Duplicates::Only, ..Filter::default() };
        assert_eq!(shown(&f), ["ramp", "twin"]);
        assert_eq!(f.count_on(), 1);
    }
}
