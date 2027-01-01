//! Example map detector: find runs of 0xFF bytes longer than N.
//!
//! Erased flash reads as 0xFF, so long runs of it are free space. Each run is
//! proposed as a one-row map of bytes in the plugin's own pack, and listed in
//! the plugin console. Capabilities: `image.read`, `maps.propose`, `log`.

use le_ext_sdk::{Context, NewMap, Storage, plugin};

/// Bytes read from the host at a time.
const CHUNK: usize = 64 * 1024;
/// At most this many runs are proposed.
const MAX_RUNS: usize = 1000;
/// The longest map the host accepts, in cells.
const MAX_CELLS: u64 = 65_536;

fn run(ctx: &Context) -> Result<(), String> {
    let min: u64 = ctx.param("min", 64)?;
    let mut runs: Vec<(u64, u64)> = Vec::new();
    for &[start, end] in &ctx.ranges {
        let mut at = start;
        let mut open: Option<u64> = None;
        while at < end {
            let want = CHUNK.min((end - at) as usize);
            let bytes = le_ext_sdk::read_image(at, want)?;
            if bytes.is_empty() {
                break;
            }
            for (i, &b) in bytes.iter().enumerate() {
                let here = at + i as u64;
                match (b == 0xFF, open) {
                    (true, None) => open = Some(here),
                    (false, Some(s)) => {
                        if here - s > min {
                            runs.push((s, here - s));
                        }
                        open = None;
                    }
                    _ => {}
                }
            }
            at += bytes.len() as u64;
        }
        if let Some(s) = open {
            if at - s > min {
                runs.push((s, at - s));
            }
        }
    }

    le_ext_sdk::log(&format!("{} run{} of 0xFF longer than {min} bytes", runs.len(), if runs.len() == 1 { "" } else { "s" }));
    for &(start, len) in runs.iter().take(MAX_RUNS) {
        le_ext_sdk::log(&format!("  {start:08X}  {len} bytes"));
        let mut map = NewMap::new(format!("FF run at {start:08X}"), start, len.min(MAX_CELLS) as u32, 1, Storage::U8);
        map.description = format!("{len} bytes of 0xFF from {start:08X}");
        map.folder = "Free space".into();
        le_ext_sdk::propose_map(&map)?;
    }
    if runs.len() > MAX_RUNS {
        le_ext_sdk::log(&format!("only the first {MAX_RUNS} are proposed"));
    }
    Ok(())
}

plugin!(run);
