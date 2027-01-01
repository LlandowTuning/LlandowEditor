//! Click a column heading to sort a table of maps: the Map manager's map table
//! and the Item summary.
//!
//! The first click sorts by that column, the second reverses it, the third
//! goes back to the order the maps are kept in. The choice is kept while the
//! editor runs, as the Smooth button's options are. The order itself is worked
//! out when the rows, the column or the direction change, never every frame.

use std::cmp::Ordering;

use eframe::egui::{self, RichText};
use le_core::maps::{MapDef, Pack};

use super::list::{ItemKind, MapIndex};
use crate::grid::HexGrid;

/// The column a table is sorted by, and which way.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(super) struct Sort {
    pub column: usize,
    pub descending: bool,
}

impl Sort {
    /// What a click on the heading of `column` makes of the sort: ascending,
    /// then descending, then none.
    fn after_click(sort: Option<Sort>, column: usize) -> Option<Sort> {
        match sort {
            Some(s) if s.column == column && !s.descending => Some(Sort { column, descending: true }),
            Some(s) if s.column == column => None,
            _ => Some(Sort { column, descending: false }),
        }
    }
}

fn memory_id(table: &'static str) -> egui::Id {
    egui::Id::unique(("map-table-sort", table))
}

/// How `table` is sorted now; `None` is the order its maps are kept in.
pub(super) fn current(ctx: &egui::Context, table: &'static str) -> Option<Sort> {
    ctx.data(|d| d.get_temp(memory_id(table)))
}

fn remember(ctx: &egui::Context, table: &'static str, sort: Option<Sort>) {
    ctx.data_mut(|d| {
        if let Some(sort) = sort {
            d.insert_temp(memory_id(table), sort);
        } else {
            d.remove::<Sort>(memory_id(table));
        }
    });
}

/// A column heading of `table` that sorts by its column when clicked, with a
/// small arrow while it does. `add` places the button, as the table lays its
/// cells out.
pub(super) fn heading(
    ui: &mut egui::Ui,
    table: &'static str,
    title: &str,
    column: usize,
    add: impl FnOnce(&mut egui::Ui, egui::Button<'_>) -> egui::Response,
) {
    let sort = current(ui.ctx(), table);
    let arrow = match sort.filter(|s| s.column == column) {
        Some(s) if s.descending => " ▼",
        Some(_) => " ▲",
        None => "",
    };
    let mut text = RichText::new(format!("{title}{arrow}")).strong();
    if !arrow.is_empty() {
        text = text.color(crate::theme::pal().accent);
    }
    let tip =
        format!("Sort by {}. Click again for the other way round, and once more for the order the maps are kept in.", title.to_lowercase());
    if add(ui, egui::Button::new(text).frame(false).truncate()).on_hover_text(tip).clicked() {
        remember(ui.ctx(), table, Sort::after_click(sort, column));
    }
}

/// What a cell is sorted as: a number where it is one, otherwise its text.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Key {
    Number(f64),
    Text(String),
}

/// Numbers before text; numbers by their value, text by [`natural`].
pub(super) fn compare(a: &Key, b: &Key) -> Ordering {
    match (a, b) {
        (Key::Number(x), Key::Number(y)) => x.total_cmp(y),
        (Key::Number(_), Key::Text(_)) => Ordering::Less,
        (Key::Text(_), Key::Number(_)) => Ordering::Greater,
        (Key::Text(x), Key::Text(y)) => natural(x, y),
    }
}

/// The number a text starts with (a sign, digits, a decimal point or comma),
/// and what follows it.
fn leading_number(text: &str) -> Option<(f64, &str)> {
    let unsigned = text.strip_prefix(['-', '+', '−']).unwrap_or(text);
    let whole = unsigned.bytes().take_while(u8::is_ascii_digit).count();
    if whole == 0 {
        return None;
    }
    let after = &unsigned[whole..];
    let decimals = match after.strip_prefix(['.', ',']) {
        Some(d) => d.bytes().take_while(u8::is_ascii_digit).count(),
        None => 0,
    };
    let end = whole + if decimals > 0 { 1 + decimals } else { 0 };
    let value: f64 = unsigned[..end].replace(',', ".").parse().ok()?;
    let negative = text.starts_with(['-', '−']);
    Some((if negative { -value } else { value }, &unsigned[end..]))
}

/// A run of digits and what follows it.
fn digits(text: &str) -> (&str, &str) {
    text.split_at(text.bytes().take_while(u8::is_ascii_digit).count())
}

/// Text in the order a person expects. A text that starts with a number sorts
/// by that number and before any that does not ("9.5 bar", "12 bar", "-" for
/// nothing); inside a text a run of digits counts as one number ("Map 2",
/// "Map 10"); capitals and small letters are the same.
pub(super) fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.trim(), b.trim());
    match (leading_number(a), leading_number(b)) {
        (Some((x, rest_a)), Some((y, rest_b))) => match x.total_cmp(&y) {
            Ordering::Equal => (a, b) = (rest_a, rest_b),
            other => return other,
        },
        (Some(_), None) => return Ordering::Less,
        (None, Some(_)) => return Ordering::Greater,
        (None, None) => {}
    }
    loop {
        let (Some(x), Some(y)) = (a.chars().next(), b.chars().next()) else {
            return a.len().cmp(&b.len());
        };
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let ((run_a, rest_a), (run_b, rest_b)) = (digits(a), digits(b));
            // As numbers of any length: the longer one is larger once the zeros in front are off.
            let (n, m) = (run_a.trim_start_matches('0'), run_b.trim_start_matches('0'));
            match n.len().cmp(&m.len()).then_with(|| n.cmp(m)) {
                Ordering::Equal => (a, b) = (rest_a, rest_b),
                other => return other,
            }
        } else {
            match x.to_lowercase().cmp(y.to_lowercase()) {
                Ordering::Equal => (a, b) = (&a[x.len_utf8()..], &b[y.len_utf8()..]),
                other => return other,
            }
        }
    }
}

/// `items` in the order `sort` asks for, by what `key` gives for each. Items
/// that sort alike stay in the order they came in, whichever way round.
pub(super) fn sorted<T>(items: impl IntoIterator<Item = T>, sort: Sort, mut key: impl FnMut(&T) -> Key) -> Vec<T> {
    let mut keyed: Vec<(Key, T)> = items.into_iter().map(|item| (key(&item), item)).collect();
    keyed.sort_by(|(x, _), (y, _)| if sort.descending { compare(y, x) } else { compare(x, y) });
    keyed.into_iter().map(|(_, item)| item).collect()
}

/// A table's rows in sorted order, kept until what they were sorted from
/// (`K`: the rows, the column, the direction) changes.
pub(super) struct Order<K> {
    made_for: Option<K>,
    rows: Vec<usize>,
}

impl<K> Default for Order<K> {
    fn default() -> Self {
        Order { made_for: None, rows: Vec::new() }
    }
}

impl<K: PartialEq> Order<K> {
    /// The rows for `key`; `make` works them out only when `key` is not the one they were last made for.
    pub(super) fn rows(&mut self, key: K, make: impl FnOnce() -> Vec<usize>) -> &[usize] {
        if self.made_for.as_ref() != Some(&key) {
            self.rows = make();
            self.made_for = Some(key);
        }
        &self.rows
    }
}

/// The Map manager's map table, in the memory of the sort choices.
pub(super) const MANAGER: &str = "manager";
/// The Item summary.
pub(super) const SUMMARY: &str = "summary";

/// What the Map manager's rows were made from: the pack, the state of the
/// definitions, the filter as typed and the sort.
pub(super) type ManagerKey = (String, (u64, u64), String, Option<Sort>);

/// The maps of `pack` that pass `keep`, as places in the pack, in the order `sort` asks for.
pub(super) fn manager_rows(pack: &Pack, keep: impl Fn(&MapDef) -> bool, sort: Option<Sort>) -> Vec<usize> {
    let rows = pack.maps.iter().enumerate().filter(|(_, m)| keep(m)).map(|(i, _)| i);
    match sort {
        Some(sort) => sorted(rows, sort, |&i| manager_key(&pack.maps[i], sort.column)),
        None => rows.collect(),
    }
}

/// What the manager's column `column` sorts a map by: Name, ID, Folder, Address, Size, Storage, Scaling, Unit.
fn manager_key(m: &MapDef, column: usize) -> Key {
    match column {
        0 => Key::Text(m.name.clone()),
        1 => Key::Text(m.symbol.clone()),
        2 => Key::Text(m.folder.clone()),
        3 => Key::Number(m.address as f64),
        // The smallest map first: by how many cells it has.
        4 => Key::Number(m.cells() as f64),
        5 => Key::Text(m.storage.label().to_string()),
        6 => Key::Text(super::manager::scaling(m)),
        _ => Key::Text(m.unit.clone()),
    }
}

/// What the Item summary's rows were sorted from.
#[derive(PartialEq)]
pub(super) struct SummaryKey {
    sort: Sort,
    /// How many rows there are and which maps they are.
    rows: (usize, u64),
    /// The state of the definitions, and the image the values are read from.
    state: (u64, u64, crate::app::document::ImageSession),
    show_ids: bool,
    /// The image's revision when the order depends on the values in it, otherwise 0.
    values: u64,
}

/// The Item summary's rows in the order `sort` asks for, as places in `items`
/// (each a map and where it is in the packs). `state` changes whenever the
/// definitions do. Sorting by Hex or Calculated reads every item's values, so
/// that order is also made again when the image changes.
pub(super) fn summary_rows<'a>(
    order: &'a mut Order<SummaryKey>,
    sort: Sort,
    items: &[(MapIndex, &String, &MapDef)],
    state: (u64, u64),
    show_ids: bool,
    grid: &HexGrid,
) -> &'a [usize] {
    let which = items.iter().fold(0u64, |h, ((pack, map), ..)| (h ^ (((*pack as u64) << 32) | *map as u64)).wrapping_mul(0x0100_0000_01b3));
    let key = SummaryKey {
        sort,
        rows: (items.len(), which),
        state: (state.0, state.1, grid.session),
        show_ids,
        values: if sort.column >= 3 { grid.image.revision() } else { 0 },
    };
    order.rows(key, || sorted(0..items.len(), sort, |&i| summary_key(items[i].2, sort.column, show_ids, &grid.image)))
}

/// What the summary's column `column` sorts a map by: Item name, Type, Location, Hex, Calculated.
fn summary_key(m: &MapDef, column: usize, show_ids: bool, image: &le_core::Image) -> Key {
    let kind = ItemKind::of(m);
    match column {
        0 => Key::Text(super::label_of(m, show_ids)),
        1 => Key::Text(kind.label().to_string()),
        2 => Key::Number(m.address as f64),
        _ => {
            let (hex, calculated) = super::summary_values(m, image, kind);
            if column == 4 {
                Key::Text(calculated)
            } else if kind == ItemKind::Constant
                && let Ok(raw) = u64::from_str_radix(&hex, 16)
            {
                // A constant's stored value is one hex number: by its size, not letter by letter.
                Key::Number(raw as f64)
            } else {
                Key::Text(hex)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mixed_column_sorts_numbers_as_numbers_and_text_after_them() {
        let column = ["12.5 rpm", "Set", "0 … 100 %", "-40 °C", "9 bar", "100", "Not set", "0,5 bar", "", "−3"];
        let up = sorted(column, Sort { column: 0, descending: false }, |t| Key::Text(t.to_string()));
        assert_eq!(up, ["-40 °C", "−3", "0 … 100 %", "0,5 bar", "9 bar", "12.5 rpm", "100", "", "Not set", "Set"]);
        let down = sorted(column, Sort { column: 0, descending: true }, |t| Key::Text(t.to_string()));
        assert_eq!(down, up.iter().rev().copied().collect::<Vec<_>>());

        // Inside a name a run of digits is one number, and capitals do not matter.
        let names = ["Map 10", "map 2", "Map 1", "KF 007", "kf 7b", "Boost"];
        let by_name = sorted(names, Sort { column: 0, descending: false }, |t| Key::Text(t.to_string()));
        assert_eq!(by_name, ["Boost", "KF 007", "kf 7b", "Map 1", "map 2", "Map 10"]);

        // A number given as a number comes before every text, however the text reads.
        let keys = [Key::Text("5".into()), Key::Number(1e9), Key::Number(-2.0), Key::Text("a".into())];
        let order = sorted(0..keys.len(), Sort { column: 0, descending: false }, |&i| keys[i].clone());
        assert_eq!(order, [2, 1, 0, 3]);
    }

    #[test]
    fn a_heading_sorts_up_then_down_then_not_at_all_and_rows_alike_keep_their_order() {
        let up = Sort::after_click(None, 2);
        assert_eq!(up, Some(Sort { column: 2, descending: false }));
        let down = Sort::after_click(up, 2);
        assert_eq!(down, Some(Sort { column: 2, descending: true }));
        assert_eq!(Sort::after_click(down, 2), None);
        assert_eq!(Sort::after_click(down, 0), Some(Sort { column: 0, descending: false }), "another column starts ascending");

        let rows = [("b", 1), ("a", 1), ("c", 0)];
        for descending in [false, true] {
            let got = sorted(rows, Sort { column: 0, descending }, |r| Key::Number(f64::from(r.1)));
            let alike: Vec<_> = got.iter().filter(|r| r.1 == 1).map(|r| r.0).collect();
            assert_eq!(alike, ["b", "a"]);
        }
    }
}
