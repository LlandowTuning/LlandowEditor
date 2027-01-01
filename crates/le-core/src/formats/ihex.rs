//! Intel HEX: record types 00 data, 01 end of file, 02 extended segment
//! address, 03 start segment address, 04 extended linear address, 05 start
//! linear address.

use super::{
    DataRecord, FileImage, FormatError, FormatInfo, HexAddressing, HexInfo, HexStart, Layout, ReadOptions, assemble, decode_hex,
    detect_line_ending, push_hex, record_size, strip_bom, trim,
};

/// Read an Intel HEX file.
pub fn read_ihex(input: &[u8], opts: &ReadOptions) -> Result<FileImage, FormatError> {
    let text = strip_bom(input);
    let mut recs = Vec::new();
    // Added to each data record's 16-bit offset.
    let mut upper: u64 = 0;
    // Under type 02 an offset wraps inside its 64 KiB segment.
    let mut segment_mode = false;
    let (mut saw_linear, mut saw_segment) = (false, false);
    let mut start: Option<HexStart> = None;
    let mut eof_line = 0;

    for (i, raw) in text.split(|&b| b == b'\n').enumerate() {
        let line = i + 1;
        let l = trim(raw);
        if l.is_empty() {
            continue;
        }
        if eof_line > 0 {
            return Err(FormatError::new(line, format!("content after the end-of-file record on line {eof_line}")));
        }
        if l[0] != b':' {
            return Err(FormatError::new(line, "record does not start with ':'"));
        }
        let b = decode_hex(&l[1..], line)?;
        if b.len() < 5 {
            return Err(FormatError::new(line, "record is too short"));
        }
        let n = b[0] as usize;
        if b.len() != n + 5 {
            return Err(FormatError::new(line, format!("byte count says {n} data bytes but the record holds {}", b.len() - 5)));
        }
        let sum = b.iter().fold(0u8, |a, &x| a.wrapping_add(x));
        if sum != 0 {
            let want = b[..b.len() - 1].iter().fold(0u8, |a, &x| a.wrapping_add(x)).wrapping_neg();
            return Err(FormatError::new(line, format!("checksum is {:02X}, should be {want:02X}", b[b.len() - 1])));
        }
        let offset = u16::from_be_bytes([b[1], b[2]]) as u64;
        let kind = b[3];
        let data = &b[4..4 + n];
        let need = |len: usize, what: &str| {
            if n == len { Ok(()) } else { Err(FormatError::new(line, format!("{what} record must hold {len} data bytes, not {n}"))) }
        };
        match kind {
            0x00 => {
                if segment_mode && offset as usize + n > 0x1_0000 {
                    // Wraps to offset 0 of the same segment.
                    let first = 0x1_0000 - offset as usize;
                    recs.push(DataRecord { addr: upper + offset, data: data[..first].to_vec(), line });
                    recs.push(DataRecord { addr: upper, data: data[first..].to_vec(), line });
                } else {
                    let addr = upper + offset;
                    if addr + n as u64 > 1 << 32 {
                        return Err(FormatError::at(line, addr, "data runs past the 32-bit address space"));
                    }
                    recs.push(DataRecord { addr, data: data.to_vec(), line });
                }
            }
            0x01 => {
                need(0, "end-of-file")?;
                eof_line = line;
            }
            0x02 => {
                need(2, "extended segment address")?;
                upper = (u16::from_be_bytes([data[0], data[1]]) as u64) << 4;
                segment_mode = true;
                saw_segment = true;
            }
            0x03 | 0x05 => {
                need(4, "start address")?;
                let s = if kind == 0x03 {
                    HexStart::Segment { cs: u16::from_be_bytes([data[0], data[1]]), ip: u16::from_be_bytes([data[2], data[3]]) }
                } else {
                    HexStart::Linear(u32::from_be_bytes([data[0], data[1], data[2], data[3]]))
                };
                if start.is_some_and(|old| old != s) {
                    return Err(FormatError::new(line, "a second, different start address record"));
                }
                start = Some(s);
            }
            0x04 => {
                need(2, "extended linear address")?;
                upper = (u16::from_be_bytes([data[0], data[1]]) as u64) << 16;
                segment_mode = false;
                saw_linear = true;
            }
            other => return Err(FormatError::new(line, format!("unknown record type {other:02X}"))),
        }
    }
    if eof_line == 0 {
        return Err(FormatError::new(0, "no end-of-file record (type 01); the file may be cut short"));
    }

    let size = record_size(&recs, 16);
    let (base_address, bytes, blocks) = assemble(recs, opts)?;
    let addressing = if saw_linear {
        HexAddressing::Linear
    } else if saw_segment {
        HexAddressing::Segment
    } else {
        HexAddressing::None
    };
    let layout = Layout {
        base_address,
        blocks,
        fill: opts.fill,
        record_size: size,
        line_ending: detect_line_ending(text),
        info: FormatInfo::IntelHex(HexInfo { addressing, start }),
    };
    Ok(FileImage { bytes, layout })
}

/// Write the layout's blocks as Intel HEX. Records hold `record_size` bytes
/// and never cross a 64 KiB boundary; an address record (02 or 04) opens
/// every 64 KiB window. A layout from another format is written with linear
/// addressing and no start record.
pub fn write_ihex(bytes: &[u8], layout: &Layout) -> Result<Vec<u8>, FormatError> {
    layout.check(bytes)?;
    let info = match &layout.info {
        FormatInfo::IntelHex(h) => *h,
        _ => HexInfo::default(),
    };
    let n = if layout.record_size == 0 { 16 } else { layout.record_size as u64 };
    let top = layout.blocks.last().map_or(0, |b| b.end());
    let addressing = match info.addressing {
        HexAddressing::None if top > 0x1_0000 => HexAddressing::Linear,
        HexAddressing::Segment if top > 0x10_0000 => HexAddressing::Linear,
        a => a,
    };
    let nl = layout.line_ending.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() * 2 + bytes.len() / n as usize * 14 + 32);
    let record = |out: &mut Vec<u8>, offset: u16, kind: u8, data: &[u8]| {
        let mut r = Vec::with_capacity(data.len() + 5);
        r.push(data.len() as u8);
        r.extend_from_slice(&offset.to_be_bytes());
        r.push(kind);
        r.extend_from_slice(data);
        r.push(r.iter().fold(0u8, |a, &x| a.wrapping_add(x)).wrapping_neg());
        out.push(b':');
        push_hex(out, &r);
        out.extend_from_slice(nl);
    };

    let base = layout.base_address as u64;
    let mut window: Option<u64> = None;
    for b in &layout.blocks {
        let mut pos = b.start as u64;
        while pos < b.end() {
            let w = pos >> 16;
            let end = b.end().min(pos + n).min((w + 1) << 16);
            if addressing != HexAddressing::None && window != Some(w) {
                match addressing {
                    HexAddressing::Segment => record(&mut out, 0, 0x02, &((w << 12) as u16).to_be_bytes()),
                    _ => record(&mut out, 0, 0x04, &(w as u16).to_be_bytes()),
                }
                window = Some(w);
            }
            record(&mut out, pos as u16, 0x00, &bytes[(pos - base) as usize..(end - base) as usize]);
            pos = end;
        }
    }
    match info.start {
        Some(HexStart::Segment { cs, ip }) => {
            let mut d = cs.to_be_bytes().to_vec();
            d.extend_from_slice(&ip.to_be_bytes());
            record(&mut out, 0, 0x03, &d);
        }
        Some(HexStart::Linear(eip)) => record(&mut out, 0, 0x05, &eip.to_be_bytes()),
        None => {}
    }
    record(&mut out, 0, 0x01, &[]);
    Ok(out)
}
