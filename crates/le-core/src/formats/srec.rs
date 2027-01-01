//! Motorola S-record: S0 header, S1/S2/S3 data, S5/S6 record count, S7/S8/S9
//! termination with start address.

use super::{
    DataRecord, FileImage, FormatError, FormatInfo, Layout, ReadOptions, SrecCount, SrecHeader, SrecInfo, SrecKind, assemble, decode_hex,
    detect_line_ending, push_hex, record_size, strip_bom, trim,
};

fn be(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0u64, |a, &b| a << 8 | b as u64)
}

/// Read a Motorola S-record file.
pub fn read_srec(input: &[u8], opts: &ReadOptions) -> Result<FileImage, FormatError> {
    let text = strip_bom(input);
    let mut recs = Vec::new();
    let mut header: Option<SrecHeader> = None;
    let mut data_kind: Option<SrecKind> = None;
    let mut count: Option<SrecCount> = None;
    let mut start: Option<u32> = None;
    let mut end_line = 0;
    let mut data_records: u64 = 0;

    for (i, raw) in text.split(|&b| b == b'\n').enumerate() {
        let line = i + 1;
        let l = trim(raw);
        if l.is_empty() {
            continue;
        }
        if end_line > 0 {
            return Err(FormatError::new(line, format!("content after the termination record on line {end_line}")));
        }
        if l.len() < 2 || l[0] != b'S' || !l[1].is_ascii_digit() {
            return Err(FormatError::new(line, "record does not start with 'S' and a digit"));
        }
        let kind = l[1];
        let b = decode_hex(&l[2..], line)?;
        if b.is_empty() {
            return Err(FormatError::new(line, "record is too short"));
        }
        let n = b[0] as usize;
        if b.len() != n + 1 {
            return Err(FormatError::new(line, format!("byte count says {n} bytes follow but the record holds {}", b.len() - 1)));
        }
        let sum = b.iter().fold(0u8, |a, &x| a.wrapping_add(x));
        if sum != 0xFF {
            let want = !b[..b.len() - 1].iter().fold(0u8, |a, &x| a.wrapping_add(x));
            return Err(FormatError::new(line, format!("checksum is {:02X}, should be {want:02X}", b[b.len() - 1])));
        }
        let aw = match kind {
            b'0' | b'1' | b'5' | b'9' => 2,
            b'2' | b'6' | b'8' => 3,
            b'3' | b'7' => 4,
            _ => return Err(FormatError::new(line, format!("unknown record type S{}", kind as char))),
        };
        // Count byte covers address, data and checksum.
        if n < aw + 1 {
            return Err(FormatError::new(
                line,
                format!("S{} record needs at least {} bytes after the count, has {n}", kind as char, aw + 1),
            ));
        }
        let addr = be(&b[1..1 + aw]);
        let data = &b[1 + aw..b.len() - 1];
        match kind {
            b'0' => {
                if header.is_some() {
                    return Err(FormatError::new(line, "a second S0 header record"));
                }
                header = Some(SrecHeader { address: addr as u16, data: data.to_vec() });
            }
            b'1' | b'2' | b'3' => {
                let k = match kind {
                    b'1' => SrecKind::S1,
                    b'2' => SrecKind::S2,
                    _ => SrecKind::S3,
                };
                data_kind = data_kind.max(Some(k));
                if addr + data.len() as u64 > 1 << 32 {
                    return Err(FormatError::at(line, addr, "data runs past the 32-bit address space"));
                }
                recs.push(DataRecord { addr, data: data.to_vec(), line });
                data_records += 1;
            }
            b'5' | b'6' => {
                if !data.is_empty() {
                    return Err(FormatError::new(line, "count record must not hold data"));
                }
                if addr != data_records {
                    return Err(FormatError::new(line, format!("count record says {addr} data records, the file has {data_records}")));
                }
                count = Some(if kind == b'5' { SrecCount::S5 } else { SrecCount::S6 });
            }
            _ => {
                // S7 / S8 / S9
                if !data.is_empty() {
                    return Err(FormatError::new(line, "termination record must not hold data"));
                }
                start = Some(addr as u32);
                end_line = line;
            }
        }
    }

    let size = record_size(&recs, 32);
    let (base_address, bytes, blocks) = assemble(recs, opts)?;
    let layout = Layout {
        base_address,
        blocks,
        fill: opts.fill,
        record_size: size,
        line_ending: detect_line_ending(text),
        info: FormatInfo::SRecord(SrecInfo { header, data_kind: data_kind.unwrap_or_default(), count, start }),
    };
    Ok(FileImage { bytes, layout })
}

/// Write the layout's blocks as S-records. The data kind is the layout's, or
/// wider if the addresses or start address need it. A layout from another
/// format is written as S3 with no header, an S5 count and S7 start of 0.
pub fn write_srec(bytes: &[u8], layout: &Layout) -> Result<Vec<u8>, FormatError> {
    layout.check(bytes)?;
    let info = match &layout.info {
        FormatInfo::SRecord(s) => s.clone(),
        _ => SrecInfo { header: None, data_kind: SrecKind::S3, count: Some(SrecCount::S5), start: Some(0) },
    };
    let top = layout.blocks.last().map_or(0, |b| b.end()).max(info.start.map_or(0, |s| s as u64 + 1));
    let kind =
        [SrecKind::S1, SrecKind::S2, SrecKind::S3].into_iter().find(|k| *k >= info.data_kind && top <= k.limit()).unwrap_or(SrecKind::S3);
    let aw = kind.address_bytes();
    let max_data = 255 - 1 - aw as u64;
    let n = if layout.record_size == 0 { 32 } else { (layout.record_size as u64).min(max_data) };

    let nl = layout.line_ending.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() * 2 + bytes.len() / n as usize * 16 + 64);
    let record = |out: &mut Vec<u8>, digit: u8, addr: u64, aw: usize, data: &[u8]| {
        let mut r = Vec::with_capacity(data.len() + aw + 2);
        r.push((aw + data.len() + 1) as u8);
        r.extend_from_slice(&addr.to_be_bytes()[8 - aw..]);
        r.extend_from_slice(data);
        r.push(!r.iter().fold(0u8, |a, &x| a.wrapping_add(x)));
        out.push(b'S');
        out.push(digit);
        push_hex(out, &r);
        out.extend_from_slice(nl);
    };

    if let Some(h) = &info.header {
        if h.data.len() > 252 {
            return Err(FormatError::new(0, format!("S0 header is {} bytes; at most 252 fit in a record", h.data.len())));
        }
        record(&mut out, b'0', h.address as u64, 2, &h.data);
    }
    let digit = match kind {
        SrecKind::S1 => b'1',
        SrecKind::S2 => b'2',
        SrecKind::S3 => b'3',
    };
    let base = layout.base_address as u64;
    let mut written: u64 = 0;
    for b in &layout.blocks {
        let mut pos = b.start as u64;
        while pos < b.end() {
            let end = b.end().min(pos + n);
            record(&mut out, digit, pos, aw, &bytes[(pos - base) as usize..(end - base) as usize]);
            written += 1;
            pos = end;
        }
    }
    match info.count {
        Some(SrecCount::S5) if written <= 0xFFFF => record(&mut out, b'5', written, 2, &[]),
        Some(_) if written <= 0xFF_FFFF => record(&mut out, b'6', written, 3, &[]),
        Some(_) => return Err(FormatError::new(0, format!("{written} data records is too many for a count record"))),
        None => {}
    }
    if let Some(s) = info.start {
        let term = match kind {
            SrecKind::S1 => b'9',
            SrecKind::S2 => b'8',
            SrecKind::S3 => b'7',
        };
        record(&mut out, term, s as u64, aw, &[]);
    }
    Ok(out)
}
