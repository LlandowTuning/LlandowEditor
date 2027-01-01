//! ASAM MDF 3 / MF4 numeric measurements. Use each group's time master.
//! Never substitute a sample index for an absent clock.
use super::{Import, MAX_COLUMNS, MAX_FILE, MAX_VALUES, read};
use falcon_mdf::{
    Mf4File, OpenOptions,
    blocks::EvSyncType,
    io::memory::MemorySource,
    mdf3::{Mdf3File, blocks::Mdf3ChannelType, conversions::Mdf3ConversionOutput},
};
use le_telemetry::{Channel, Log, Mark, Quality, Sample};
use std::{path::Path, sync::Arc};

/// The MDF library reads a conversion formula by calling itself for every
/// bracket or sign, and works it out the same way. A long one overflows the
/// stack and ends the program, so longer formulas never reach the library.
const MAX_FORMULA: usize = 512;
const LONG_FORMULA: &str = "An MDF conversion formula is too long to read safely.";

/// Every MDF 4 algebraic conversion block, wherever a link may point at it.
fn v4_formulas_fit(bytes: &[u8]) -> bool {
    let number = |at: usize| Some(u64::from_le_bytes(bytes.get(at..at.checked_add(8)?)?.try_into().ok()?) as usize);
    let fits = |block: usize| -> Option<bool> {
        let links = number(block + 16)?;
        let kind = block.checked_add(24)?.checked_add(links.checked_mul(8)?)?;
        // Type 3 is algebraic; its formula is the fifth link.
        if links < 5 || *bytes.get(kind)? != 3 {
            return None;
        }
        let text = number(block + 56)?;
        Some(text == 0 || number(text.checked_add(8)?)? <= 24 + MAX_FORMULA)
    };
    bytes.windows(4).enumerate().all(|(at, id)| id != b"##CC" || fits(at).unwrap_or(true))
}

/// An MDF 3 conversion block of type 10 holds its formula after 46 bytes.
fn v3_formula_fits(bytes: &[u8], address: u32, big_endian: bool) -> bool {
    let Some(block) = bytes.get(address as usize..).filter(|b| address > 0 && b.len() >= 46 && b.starts_with(b"CC")) else {
        return true;
    };
    let word = |at: usize| {
        if big_endian { u16::from_be_bytes([block[at], block[at + 1]]) } else { u16::from_le_bytes([block[at], block[at + 1]]) }
    };
    word(42) != 10 || usize::from(word(2)) <= 46 + MAX_FORMULA
}

pub(crate) fn load(path: &Path) -> Result<Log, String> {
    let bytes = read(path, MAX_FILE, false)?;
    let mut data = Import::default();
    data.log.name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if bytes.len() < 64 || !bytes.starts_with(b"MDF ") {
        return Err("Expected a finalised ASAM MDF 3 or MDF 4 file.".into());
    }
    let (start, omitted) = match bytes[8] {
        b'3' => v3(&mut data, bytes)?,
        b'4' => v4(&mut data, bytes)?,
        _ => return Err("Unsupported MDF revision. Use MDF 3 or MDF 4.".into()),
    };
    if data.log.channels.is_empty() {
        return Err("No numeric MDF measurements with a time master. Raw bus frames and untimed channels need a decoded export.".into());
    }
    if omitted > 0 {
        data.log.warnings.push(format!("Skipped {omitted} channels in untimed groups, bus records or non-numeric data."));
    }
    // finish() moves zero to the first measurement. Keep wall-clock time at
    // that same instant, avoiding precision loss from adding UTC to every row.
    data.log.start_utc = start.zip(data.earliest).map(|(origin, first)| origin + first);
    data.finish()
}

fn error(e: falcon_mdf::Mf4Error) -> String {
    format!("Could not decode MDF measurements. {e}")
}

fn group_limit(count: u64, width: usize, channels: usize, used: usize) -> Result<(), String> {
    if count.saturating_mul(width as u64) > MAX_FILE as u64 {
        return Err("MDF group exceeds the 256 MiB decoded record limit.".into());
    }
    if count.saturating_mul(channels.saturating_sub(1).max(1) as u64) > MAX_VALUES.saturating_sub(used) as u64 {
        return Err("MDF recording exceeds five million channel samples.".into());
    }
    Ok(())
}

fn seconds(mut times: Vec<f64>, unit: &str, expected: u64) -> Result<Vec<f64>, String> {
    let factor = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "s" | "sec" | "second" | "seconds" => 1.,
        "ms" | "msec" => 1e-3,
        "us" | "µs" | "μs" => 1e-6,
        "ns" => 1e-9,
        "min" => 60.,
        other => return Err(format!("Unknown MDF time unit '{other}'.")),
    };
    for t in &mut times {
        *t *= factor;
    }
    if times.len() as u64 != expected || times.iter().any(|t| !t.is_finite()) || !times.is_sorted() {
        return Err("The MDF time master is incomplete, invalid or out of order.".into());
    }
    Ok(times)
}

fn add(data: &mut Import, mut channel: Channel, times: &[f64], values: Vec<f64>, valid: Option<Vec<bool>>) -> Result<(), String> {
    if times.len() != values.len() || valid.as_ref().is_some_and(|v| v.len() != times.len()) {
        return Err(format!("MDF channel '{}' does not have a reading per timestamp.", channel.name));
    }
    channel.samples.reserve(times.len());
    let idx = data.channel(channel)?;
    for (i, (&t, v)) in times.iter().zip(values).enumerate() {
        let quality = if valid.as_ref().is_some_and(|mask| !mask[i]) {
            Quality::Unavailable
        } else if !v.is_finite() {
            Quality::Error
        } else {
            Quality::Good
        };
        if quality != Quality::Good {
            data.bad += 1;
        }
        data.add(idx, Sample { t, value: (quality == Quality::Good).then_some(v), quality, ..Sample::default() })?;
    }
    Ok(())
}

fn v4(data: &mut Import, bytes: Vec<u8>) -> Result<(Option<f64>, usize), String> {
    if !v4_formulas_fit(&bytes) {
        return Err(LONG_FORMULA.into());
    }
    let options = OpenOptions {
        build_channels_db: false,
        parallel_parsing: false,
        max_alloc: 16 * 1024 * 1024,
        max_decompressed: MAX_FILE as u64,
        ..Default::default()
    };
    let file = Mf4File::from_bytes_with_options(bytes, options).map_err(error)?;
    if file.unfinalized().is_some() {
        return Err("Finalise this MF4 recording in the source tool before importing it.".into());
    }
    if file.channel_count() > MAX_COLUMNS {
        return Err("MDF recording exceeds 4,096 channels.".into());
    }
    data.log.format = format!("ASAM MDF {}", file.version());
    let start = file.start_time().as_unix_seconds();
    let mut omitted = 0;
    for (d, dg) in file.data_groups().iter().enumerate() {
        for (g, group) in dg.channel_groups.iter().enumerate() {
            let count = group.sample_count;
            let Some(master) = group.master_channel().filter(|c| {
                !group.is_bus_event()
                    && !group.is_vlsd()
                    && count > 0
                    && c.is_time_channel()
                    && !c.is_array()
                    && c.value_kind().is_numeric()
            }) else {
                omitted += group.channel_count();
                continue;
            };
            let channels: Vec<_> = group
                .channels
                .iter()
                .enumerate()
                .filter(|(_, c)| !c.is_master() && !c.is_array() && c.is_numeric() && c.value_kind().is_numeric())
                .collect();
            omitted += group.channel_count().saturating_sub(1 + channels.len());
            if channels.is_empty() {
                continue;
            }
            group_limit(count, group.record_size(dg.rec_id_size()), channels.len() + 1, data.count)?;
            let times = seconds(file.channel_timestamps(master).map_err(error)?, &master.unit, count)?;
            let signals = file.signals(&channels.iter().map(|&(_, c)| c).collect::<Vec<_>>()).map_err(error)?;
            for ((index, c), signal) in channels.into_iter().zip(signals) {
                let channel = Channel {
                    source: format!("MDF {d}.{g} {}", group.acquisition_name).trim_end().into(),
                    id: format!("{index}:{}", c.name),
                    name: c.name.clone(),
                    unit: c.unit.clone(),
                    ..Default::default()
                };
                add(data, channel, &times, signal.values_f64().map_err(error)?, signal.validity())?;
            }
        }
    }
    for event in file.events().iter().filter(|e| e.sync_type == EvSyncType::Time) {
        if !event.name.is_empty() && event.position().is_finite() {
            data.log.marks.push(Mark { t: event.position(), label: event.name.clone() });
        }
    }
    Ok(((start > 0.).then_some(start), omitted))
}

fn v3(data: &mut Import, bytes: Vec<u8>) -> Result<(Option<f64>, usize), String> {
    // Kept to look at conversion blocks before the library parses them.
    let raw = bytes.clone();
    let big_endian = raw.get(24..26).is_some_and(|order| order != [0, 0]);
    let file = Mdf3File::from_source(Arc::new(MemorySource::new(bytes))).map_err(error)?;
    if file.channel_count() > MAX_COLUMNS {
        return Err("MDF recording exceeds 4,096 channels.".into());
    }
    data.log.format = format!("ASAM MDF {}", file.version());
    let mut omitted = 0;
    for (d, dg) in file.data_groups().iter().enumerate() {
        for (g, group) in dg.channel_groups.iter().enumerate() {
            let Some(master) = group.channels.iter().position(|c| c.is_time()) else {
                omitted += group.channels.len();
                continue;
            };
            if group.cycle_count == 0 {
                continue;
            }
            let count = u64::from(group.cycle_count);
            // The MDF 3 reader decodes the entire group, even for one channel.
            group_limit(count, group.record_size as usize, group.channels.len(), data.count)?;
            if !group.channels.iter().all(|c| v3_formula_fits(&raw, c.conversion_addr, big_endian)) {
                return Err(LONG_FORMULA.into());
            }
            let clock = file.channel_physical(d, g, master).map_err(error)?;
            if !clock.kind().is_numeric() {
                return Err("The MDF time master is not numeric.".into());
            }
            let times = seconds(clock.to_f64(), &group.channels[master].unit, count)?;
            for (index, c) in group.channels.iter().enumerate() {
                if index == master {
                    continue;
                }
                if c.channel_type != Mdf3ChannelType::Data
                    || matches!(c.data_type, 7 | 8)
                    || file.channel_conversion(d, g, index).map_err(error)?.output() != Mdf3ConversionOutput::Numeric
                {
                    omitted += 1;
                    continue;
                }
                let values = file.channel_physical(d, g, index).map_err(error)?;
                let channel = Channel {
                    source: format!("MDF {d}.{g}"),
                    id: format!("{index}:{}", c.name),
                    name: c.name.clone(),
                    unit: c.unit.clone(),
                    ..Default::default()
                };
                add(data, channel, &times, values.to_f64(), None)?;
            }
        }
    }
    Ok((file.start_time_ns().map(|t| t as f64 * 1e-9), omitted))
}

#[cfg(test)]
mod tests {
    use super::*;
    use falcon_mdf::{Conversion, Mf4Writer, SignalValues};

    fn read_fixture(name: &str, bytes: &[u8]) -> Result<Log, String> {
        let path = std::env::temp_dir().join(format!("le-mdf-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let out = crate::load(&path, &Default::default());
        std::fs::remove_file(path).unwrap();
        out
    }

    #[test]
    fn mf4_physical_units_validity_and_independent_clocks() {
        let mut file = Mf4Writer::with_start_time_ns(1_700_000_000_000_000_000);
        file.set_compression(true);
        let first = file.add_group(&[1.0, 1.1, 1.2]).unwrap();
        first
            .add_channel_typed_with(
                "Speed",
                "km/h",
                SignalValues::U16(vec![20, 40, 60]),
                Some(&[true, false, true]),
                Some(Conversion::Linear { factor: 0.5, offset: 2.0 }),
            )
            .unwrap();
        first.add_channel_typed("Mode", "", SignalValues::Str(vec!["idle".into(), "idle".into(), "run".into()])).unwrap();
        file.add_group(&[1.25, 1.75]).unwrap().add_channel("Speed", "rpm", &[850., 885.]).unwrap();
        let mut bytes = Vec::new();
        file.write(&mut bytes).unwrap();
        let log = read_fixture("two-groups.mf4", &bytes).unwrap();
        assert_eq!(log.channels.len(), 2);
        assert_eq!(log.start_utc, Some(1_700_000_001.0));
        assert_eq!(log.channels[0].unit, "km/h");
        assert_ne!(log.channels[0].key(), log.channels[1].key());
        assert_eq!(log.channels[0].samples[0].number(), Some(12.));
        assert_eq!(log.channels[0].samples[1].quality, Quality::Unavailable);
        assert_eq!(log.channels[0].samples[2].number(), Some(32.));
        assert_eq!(log.channels[1].samples[0].t, 0.25);
        assert_eq!(log.duration(), 0.75);
        assert!(log.warnings.iter().any(|w| w.contains("non-numeric")));
    }

    // Small MDF 3.10 file with a fixed record of time (double) and speed (u16).
    fn mdf3() -> Vec<u8> {
        let mut b = vec![0u8; 714];
        b[..12].copy_from_slice(b"MDF     3.10");
        b[28..30].copy_from_slice(&310u16.to_le_bytes());
        for (pos, block, size) in [(64, b"HD", 164u16), (228, b"DG", 24), (252, b"CG", 26), (278, b"CN", 218), (496, b"CN", 218)] {
            b[pos..pos + 2].copy_from_slice(block);
            b[pos + 2..pos + 4].copy_from_slice(&size.to_le_bytes());
        }
        for (pos, value) in [(68, 228u32), (236, 252), (244, 714), (260, 278), (274, 2), (282, 496)] {
            b[pos..pos + 4].copy_from_slice(&value.to_le_bytes());
        }
        b[80] = 1;
        b[248] = 1;
        b[270] = 2;
        b[272] = 10;
        b[302] = 1;
        b[304..308].copy_from_slice(b"time");
        b[466] = 64;
        b[468] = 3;
        b[522..525].copy_from_slice(b"rpm");
        b[682] = 64;
        b[684] = 16;
        for (t, v) in [(0.125f64, 800u16), (0.375, 850)] {
            b.extend_from_slice(&t.to_le_bytes());
            b.extend_from_slice(&v.to_le_bytes());
        }
        b
    }

    #[test]
    fn mdf3_checks_clock_record_counts_and_magic() {
        let mut bytes = mdf3();
        let log = read_fixture("speed.dat", &bytes).unwrap();
        assert_eq!(log.channels[0].name, "rpm");
        assert_eq!(log.channels[0].samples[1].number(), Some(850.));
        assert_eq!(log.duration(), 0.25);
        assert!(read_fixture("short.mdf", &bytes[..bytes.len() - 1]).is_err());
        bytes[302] = 0;
        assert!(read_fixture("untimed.mdf", &bytes).unwrap_err().contains("time master"));
        bytes[302] = 1;
        bytes[274..278].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_fixture("overflow.mdf", &bytes).unwrap_err().contains("limit"));
        bytes[0] = 0;
        assert!(read_fixture("bad.mf4", &bytes).is_err());
    }

    // Deep enough to overflow the stack of a reader that follows each bracket.
    fn deep_formula() -> String {
        format!("{}X{}", "(".repeat(30_000), ")".repeat(30_000))
    }

    /// The fixture with a formula conversion on its speed channel.
    fn mdf3_with_formula(formula: &str) -> Vec<u8> {
        let mut bytes = mdf3();
        let at = bytes.len() as u32;
        let mut block = vec![0u8; 46];
        block[..2].copy_from_slice(b"CC");
        block[2..4].copy_from_slice(&((46 + formula.len()) as u16).to_le_bytes());
        block[42] = 10;
        block.extend_from_slice(formula.as_bytes());
        bytes.extend(block);
        bytes[504..508].copy_from_slice(&at.to_le_bytes());
        bytes
    }

    #[test]
    fn an_mdf3_formula_with_deep_nesting_is_refused() {
        let bytes = mdf3_with_formula(&deep_formula());
        assert!(read_fixture("nested.mdf", &bytes).unwrap_err().contains("formula"));
        let log = read_fixture("short-formula.mdf", &mdf3_with_formula("2*X")).unwrap();
        assert_eq!(log.channels[0].samples[1].number(), Some(1700.));
    }

    fn mf4_with_formula(formula: String) -> Vec<u8> {
        let mut file = Mf4Writer::new();
        let conversion = Conversion::Algebraic { formula, expr: falcon_mdf::blocks::Expr::parse("X").unwrap() };
        file.add_group(&[1.0, 2.0])
            .unwrap()
            .add_channel_typed_with("Speed", "rpm", SignalValues::U16(vec![1, 2]), None, Some(conversion))
            .unwrap();
        let mut bytes = Vec::new();
        file.write(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn an_mf4_formula_with_deep_nesting_is_refused() {
        let bytes = mf4_with_formula(deep_formula());
        assert!(read_fixture("nested.mf4", &bytes).unwrap_err().contains("formula"));
        assert!(read_fixture("short-formula.mf4", &mf4_with_formula("X".into())).is_ok());
    }
}
