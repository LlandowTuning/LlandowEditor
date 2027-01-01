//! "Export as CSV" for map values, from a map window and from the map list.
use le_core::csv_text::{MapSheet, map_values};

use super::*;

const TITLE: &str = "Export map values";

fn file_name(name: &str) -> String {
    format!("{}.csv", le_core::ltdef::file_stem(name))
}

/// The window's map as it shows it: its display, scale and units.
pub(super) fn window_text(map: &MapDef, win: &MapWindow, image: &le_core::Image) -> String {
    let scale = (win.units.alternative() || !map.scales.is_empty()).then(|| win.units.scale());
    map_values(&[MapSheet { map, show: win.show(map), scale }], image)
}

pub(super) fn from_window(map: &MapDef, win: &MapWindow, image: &le_core::Image) -> Result<(), String> {
    crate::csv_file::save_as(TITLE, file_name(&map.name), &window_text(map, win, image))
}

/// Maps chosen in the list, each as its definition shows it, and the file name
/// to offer. Refused unless every one is in the memory on screen.
pub(super) fn list_text(project: &Project, grid: &HexGrid, ids: &[(String, String)]) -> Result<(String, String), String> {
    let element = project.manifest().elements.get(grid.element_index).map(|e| e.element_id.as_str());
    let mut sheets = Vec::new();
    for (pack, map) in ids {
        let Some(map) = project.pack(pack).and_then(|p| p.map(map)) else { continue };
        if element != Some(map.element_id.as_str()) {
            return Err(format!("\"{}\" is in another memory of the project. Show that memory to export it.", map.name));
        }
        sheets.push(MapSheet { map, show: map.initial_show, scale: None });
    }
    let name = match sheets.as_slice() {
        [] => return Err("Those maps are no longer in the project.".into()),
        [one] => file_name(&one.map.name),
        _ => "map values.csv".into(),
    };
    Ok((map_values(&sheets, &grid.image), name))
}

pub(super) fn from_list(project: &Project, grid: &HexGrid, ids: &[(String, String)]) -> Result<(), String> {
    let (text, name) = list_text(project, grid, ids)?;
    crate::csv_file::save_as(TITLE, name, &text)
}
