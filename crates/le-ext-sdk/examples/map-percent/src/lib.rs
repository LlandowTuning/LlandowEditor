//! Example automation command: add a percentage (1% by default) to every cell
//! of the map the cursor is in.
//!
//! It reads the map's shown values and proposes new ones; the host rounds and
//! clamps them as typed values are, and the user previews and applies the
//! result as one undo step. Capabilities: `maps.read`, `edits.propose`, `log`.

use le_ext_sdk::{Context, plugin};

fn run(ctx: &Context) -> Result<(), String> {
    let percent: f64 = ctx.param("percent", 1.0)?;
    let index = ctx.selected_map.ok_or("put the cursor in a map first")?;
    let maps = le_ext_sdk::maps()?;
    let map = maps.iter().find(|m| m.index == index).ok_or("the selected map is not in the map list")?;
    let values = le_ext_sdk::map_values(index)?;
    let new: Vec<f64> = values.iter().map(|v| if v.is_finite() { v * (1.0 + percent / 100.0) } else { f64::NAN }).collect();
    le_ext_sdk::propose_map_values(index, &new)?;
    le_ext_sdk::log(&format!("{}: {} cells by {percent}%", map.name, map.cells()));
    Ok(())
}

plugin!(run);
