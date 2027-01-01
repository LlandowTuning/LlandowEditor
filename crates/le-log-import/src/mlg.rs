//! EFI Analytics MLVLG. The v2 file and record layout is documented in
//! https://www.efianalytics.com/TunerStudio/docs/MLG_Binary_LogFormat_2.0.pdf
//! Older v1 uses a 16-bit info offset and omits the category in each descriptor.
use super::{Import, MAX_COLUMNS};
use le_telemetry::{Channel, Gap, Mark, Quality, Sample};
use std::collections::HashSet;

fn word(buf: &[u8]) -> u16 {
    u16::from_be_bytes([buf[0], buf[1]])
}
fn dword(buf: &[u8]) -> u32 {
    u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]])
}
fn ascii(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_owned()
}

struct Field {
    kind: u8,
    offset: usize,
    scale: f64,
    shift: f64,
}
impl Field {
    /// The descriptor sizes and sum of field widths are checked before the
    /// first payload is passed to this decoder.
    fn decode(&self, data: &[u8], t: f64) -> Sample {
        let d = &data[self.offset..];
        let raw = match self.kind {
            0 | 10 => Some(d[0] as i64),
            1 => Some(d[0] as i8 as i64),
            2 | 11 => Some(word(d) as i64),
            3 => Some(word(d) as i16 as i64),
            4 | 12 => Some(dword(d) as i64),
            5 => Some(dword(d) as i32 as i64),
            6 => Some(i64::from_be_bytes(d[..8].try_into().unwrap())),
            _ => None,
        };
        let unscaled = raw.map_or_else(|| f32::from_bits(dword(d)) as f64, |v| v as f64);
        let v = (unscaled + self.shift) * self.scale;
        if v.is_finite() {
            Sample { t, raw, value: Some(v), ..Default::default() }
        } else {
            Sample { t, raw, quality: Quality::Error, ..Default::default() }
        }
    }
}

pub(crate) fn parse(import: &mut Import, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 24 {
        return Err("Incomplete MLG header".into());
    }
    let version = word(&bytes[6..]);
    let (start, stride) = match version {
        1 => (22, 55),
        2 => (24, 89),
        _ => return Err(format!("Unsupported MLG version {version}")),
    };
    let epoch = dword(&bytes[8..]);
    let data = dword(&bytes[start - 8..]) as usize;
    let size = word(&bytes[start - 4..]) as usize;
    let count = word(&bytes[start - 2..]) as usize;
    let end = start + stride * count;
    if count == 0 || count > MAX_COLUMNS || data < end || data > bytes.len() {
        return Err("Invalid MLG channel count or data offset".into());
    }
    import.log.format = format!("MLG v{version}");
    import.log.start_utc = (epoch > 0).then_some(epoch as f64);
    let mut time = None;
    let mut offset = 0;
    let mut fields = Vec::with_capacity(count);
    let mut ids = HashSet::new();
    let mut bits = false;
    for (i, d) in bytes[start..end].chunks_exact(stride).enumerate() {
        // Some writers encode the spec's bitfield codes 10, 11, 12 as
        // hexadecimal bytes. Both layouts are checked against record length.
        let kind = match d[0] {
            0x10..=0x12 => d[0] - 6,
            code => code,
        };
        let width = match kind {
            0 | 1 | 10 => 1,
            2 | 3 | 11 => 2,
            4 | 5 | 7 | 12 => 4,
            6 => 8,
            _ => {
                return Err(format!("Unsupported MLG field type {kind} at channel {}", i + 1));
            }
        };
        let (scale, shift) = if kind >= 10 {
            bits = true;
            (1., 0.)
        } else {
            (f32::from_bits(dword(&d[46..])) as f64, f32::from_bits(dword(&d[50..])) as f64)
        };
        if !scale.is_finite() || !shift.is_finite() {
            return Err(format!("Bad MLG conversion at channel {}", i + 1));
        }
        let mut name = ascii(&d[1..35]);
        if name.is_empty() {
            name = format!("Field {}", i + 1)
        }
        let unit = ascii(&d[35..45]);
        if name.eq_ignore_ascii_case("time") {
            let multiplier = match unit.to_ascii_lowercase().as_str() {
                "ms" | "msec" => Some(0.001),
                "s" | "sec" | "seconds" | "" => Some(1.),
                _ => None,
            };
            if let Some(multiplier) = multiplier {
                time = Some((i, multiplier));
            }
        }
        let mut id = name.clone();
        while !ids.insert(id.clone()) {
            id.push_str(&format!(" #{}", i + 1))
        }
        import.channel(Channel { id, name, unit, source: import.log.format.clone(), ..Default::default() })?;
        fields.push(Field { kind, offset, scale, shift });
        offset += width;
    }
    if offset != size {
        return Err("MLG record length disagrees with the field descriptors".into());
    }
    if bits {
        import.log.warnings.push("MLG bitfields are shown as unsigned masks.".into())
    }
    let mut pos = data;
    let mut tick: Option<u16> = None;
    let mut sequence: Option<u8> = None;
    let mut elapsed = 0.;
    let mut last: Option<f64> = None;
    let mut bad = 0;
    while pos < bytes.len() {
        let b = &bytes[pos..];
        let len = match b[0] {
            0 => size + 5,
            1 => 54,
            kind => return Err(format!("Unsupported MLG block {kind} at byte {pos}")),
        };
        if b.len() < len {
            import.log.warnings.push("Skipped incomplete final MLG block.".into());
            break;
        }
        pos += len;
        if b[0] == 1 {
            if import.log.marks.len() >= 100_000 {
                return Err("Too many MLG markers".into());
            }
            import.log.marks.push(Mark { t: last.unwrap_or(0.), label: ascii(&b[4..54]) });
            continue;
        }
        let now = word(&b[2..]);
        if let Some(old) = tick {
            elapsed += now.wrapping_sub(old) as f64 * 1e-5;
        }
        tick = Some(now);
        let payload = &b[4..4 + size];
        if payload.iter().fold(0u8, |a, v| a.wrapping_add(*v)) != b[size + 4] {
            bad += 1;
            continue;
        }
        // The explicit clock resolves multiple wraps of the 16-bit timer.
        let t = time.and_then(|(i, m)| fields[i].decode(payload, 0.).number().map(|v| v * m)).filter(|v| v.abs() < 1e12).unwrap_or(elapsed);
        if last.is_some_and(|prev| t < prev) {
            return Err("MLG time channel moved backwards. Split the log at the clock reset.".into());
        }
        if let (Some(prev), Some(start)) = (sequence, last) {
            let missed = b[1].wrapping_sub(prev.wrapping_add(1));
            if missed > 0 {
                import.log.dropped += u64::from(missed);
                import.log.gaps.push(Gap { start, end: t, reason: "MLG sequence gap".into() });
            }
        }
        sequence = Some(b[1]);
        last = Some(t);
        for (idx, f) in fields.iter().enumerate() {
            import.add(idx, f.decode(payload, t))?
        }
    }
    if bad > 0 {
        import.log.warnings.push(format!("Skipped {bad} MLG records with an invalid checksum."))
    }
    if time.is_none() {
        import.log.warnings.push("Using the rolling 10 µs MLG clock. Gaps longer than 655 ms can be ambiguous.".into());
    }
    Ok(())
}
