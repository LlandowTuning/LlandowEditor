//! Map finder: a detector for tables and curves that carry their own sizes.
//!
//! It looks for two layouts, every part of a record in one cell kind (8 bit,
//! 16 bit high byte first, 16 bit low byte first):
//!
//! - a table: `[nx][ny][X: nx values][Y: ny values][Z: nx*ny values]`;
//! - a curve: `[n][X: n values][Z: n values]`.
//!
//! Each find is proposed as a map with its axes, named by its shape and place
//! only ("Table 16x12 at 01A2C0"). The plugin gives no unit, no factor and no
//! axis name: it knows where a record is, not what it means. The confidence
//! says how sure the structure is, never more than 95.
//!
//! - `scan`: the search, on a slice of bytes; it also runs in native tests;
//! - `synth`: made-up images with planted maps and decoys, from a seed;
//! - `score`: the two quality figures, maps found and false proposals;
//! - `quality`: the figures the search reaches on fixed seeds.
//!
//! The last three are compiled for tests only.
//!
//! Capabilities: `image.read`, `maps.propose`, `log`.

use le_ext_sdk::{Context, NewAxis, NewMap, Storage, plugin};

#[cfg(test)]
mod quality;
pub mod scan;
#[cfg(test)]
pub mod score;
#[cfg(test)]
pub mod synth;
#[cfg(test)]
mod tests;

use scan::{Found, Kind, Options, Search};

/// Bytes read from the host at a time.
const PIECE: u64 = 4 << 20;
/// More than this, a whole file or a selection, is searched for 16-bit
/// records only, so that the search ends inside the fuel a plugin is given.
const EIGHT_BIT_LIMIT: u64 = 32 << 20;
/// The longest file that is read: a plugin has 256 MiB of memory.
const LONGEST: u64 = 128 << 20;

const TOO_DENSE: &str = "This file is too dense to search within the plugin limits. Select a part and use Structural scan.";

/// What the user chose: the saved settings, and for this run the typed
/// lowest confidence when there is one.
fn options(ctx: &Context) -> Result<Options, String> {
    let setting = |id: &str, default: &'static str| ctx.setting(id).map(str::trim).filter(|v| !v.is_empty()).unwrap_or(default).to_string();
    let (hi_lo, lo_hi) = match setting("byte_order", "auto").as_str() {
        "high byte first" => (true, false),
        "low byte first" => (false, true),
        "both" => (true, true),
        // What the project knows about this ECU; both when it knows nothing.
        _ => match ctx.ecu.big_endian() {
            Some(big) => (big, !big),
            None => (true, true),
        },
    };
    let (sixteen, eight) = match setting("cells", "16 and 8 bit").as_str() {
        "16 bit only" => (true, false),
        "8 bit only" => (false, true),
        _ => (true, true),
    };
    let typed = ctx.params.get("min_confidence").map(|v| v.trim()).filter(|v| !v.is_empty()).map(str::to_string);
    let lowest = typed.unwrap_or_else(|| setting("min_confidence", "50"));
    let min_confidence =
        lowest.parse::<u32>().ok().filter(|v| *v <= 100).ok_or("Lowest confidence must be a whole number from 0 to 100.")?;
    let most = setting("max_maps", "2000");
    let max_maps =
        most.parse::<usize>().ok().filter(|v| (1..=20_000).contains(v)).ok_or("Most maps must be a whole number from 1 to 20000.")?;
    Ok(Options {
        hi_lo: sixteen && hi_lo,
        lo_hi: sixteen && lo_hi,
        eight,
        odd_starts: setting("alignment", "even") == "any",
        min_confidence,
        max_maps,
    })
}

/// The bytes from `start` to `end`, read a piece at a time into one buffer.
fn read(start: u64, end: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity((end - start) as usize);
    let mut at = start;
    while at < end {
        let piece = le_ext_sdk::read_image(at, PIECE.min(end - at) as usize)?;
        if piece.is_empty() {
            break;
        }
        at += piece.len() as u64;
        bytes.extend_from_slice(&piece);
    }
    Ok(bytes)
}

fn storage(kind: Kind) -> (Storage, &'static str) {
    match kind {
        Kind::U8 => (Storage::U8, "8 bit"),
        Kind::U16HiLo => (Storage::U16HiLo, "16 bit high byte first"),
        Kind::U16LoHi => (Storage::U16LoHi, "16 bit low byte first"),
    }
}

/// The proposal for one find. Its name is its shape and place and nothing
/// else, so the same find has the same name in every run.
fn map(found: &Found, with_confidence: bool) -> NewMap {
    let (storage, cells) = storage(found.kind);
    let (columns, rows, values) = (found.columns, found.rows, found.values());
    let name = if found.table { format!("Table {columns}x{rows} at {values:06X}") } else { format!("Curve {columns} at {values:06X}") };
    let mut map = NewMap::new(name, values, columns, rows, storage);
    map.folder = format!("With sizes/{cells}");
    map.x_axis = Some(NewAxis::at(found.x_axis(), storage));
    map.y_axis = found.y_axis().map(|at| NewAxis::at(at, storage));
    map.column_major = found.column_major;
    map.confidence = with_confidence.then_some(found.confidence);
    let mut words = if found.table {
        format!(
            "The sizes {columns} and {rows} are stored at {:06X}, then an axis of {columns} rising numbers, an axis of {rows} and {} values, all {cells}.",
            found.start,
            columns * rows
        )
    } else {
        format!(
            "The size {columns} is stored at {:06X}, then an axis of {columns} rising numbers and {columns} values, all {cells}.",
            found.start
        )
    };
    if found.column_major {
        words.push_str(" The values read best a column at a time.");
    }
    if found.chained {
        words.push_str(" Another record of this kind lies directly beside it.");
    }
    if found.flat {
        words.push_str(" All its values are the same number.");
    }
    words.push_str(" Found by its structure alone: the name, unit and scaling are not known.");
    map.description = words;
    map
}

fn run(ctx: &Context) -> Result<(), String> {
    let mut options = options(ctx)?;
    let whole_file = !ctx.selection;
    let total: u64 = ctx.ranges.iter().map(|r| r[1].saturating_sub(r[0])).sum();
    if total > LONGEST {
        return Err("This file is too long to search in one run. Select a part of 128 MiB or less and use Structural scan.".into());
    }
    let mut note = "";
    if total > EIGHT_BIT_LIMIT && options.eight {
        // The same search for every file of one length, whatever is in it.
        if !options.hi_lo && !options.lo_hi {
            return Err("More than 32 MiB is searched for 16-bit records only, and the settings ask for 8-bit records only. Select a smaller part and use Structural scan.".into());
        }
        options.eight = false;
        note = " More than 32 MiB is searched for 16-bit records only; select a smaller part to search it for 8-bit records too.";
    }
    let mut search = Search::new(&options, total);
    let mut stopped = false;
    for &[start, end] in &ctx.ranges {
        if end <= start {
            continue;
        }
        let bytes = read(start, end)?;
        if search.add(&bytes, start).is_err() {
            // A whole-file result replaces the one before, so it is all or
            // nothing. A selection only adds, and may keep what it has.
            if whole_file {
                return Err(TOO_DENSE.into());
            }
            stopped = true;
            break;
        }
    }
    let (found, more) = search.finish();
    let with_confidence = ctx.revision >= 7;
    for f in &found {
        le_ext_sdk::propose_map(&map(f, with_confidence))?;
    }
    let tables = found.iter().filter(|f| f.table).count();
    let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    le_ext_sdk::log(&format!(
        "{} and {} with sizes, confidence {} or more.{note}",
        plural(tables, "table"),
        plural(found.len() - tables, "curve"),
        options.min_confidence
    ));
    if more {
        le_ext_sdk::log(&format!(
            "More were found: only the {} surest are proposed. Raise the lowest confidence, or the most maps in the settings.",
            options.max_maps
        ));
    }
    if stopped {
        le_ext_sdk::log("The selection is too dense to search to its end within the plugin limits. Select a smaller part.");
    }
    Ok(())
}

plugin!(run);
