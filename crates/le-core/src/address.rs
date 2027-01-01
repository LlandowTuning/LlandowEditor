//! Logical (CPU) addresses against file offsets (SPEC3 HEX-3, ADR-1…ADR-3),
//! and following a pointer stored in the image (HEX-11).
//!
//! An element's regions map logical address ranges to a backing: bytes of the
//! image at an offset, or nothing (RAM, I/O). [`AddressMap`] turns one into the
//! other. A file offset can have no logical address (no region covers it) and
//! a logical address can have no bytes (RAM).

use crate::DataMode;
use crate::project::model::{Backing, Element, RegionKind};

/// One region as the address map keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub kind: RegionKind,
    /// First logical address and length.
    pub start: u64,
    pub length: u64,
    /// The image offset of `start`, if the region has bytes.
    pub offset: Option<u64>,
}

/// The regions of one element, for translating addresses.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AddressMap {
    spans: Vec<Span>,
    /// Bytes in the element's image.
    len: u64,
}

impl AddressMap {
    pub fn new(spans: Vec<Span>, len: u64) -> Self {
        AddressMap { spans, len }
    }

    /// The element's regions, as the project keeps them.
    pub fn of(element: &Element) -> Self {
        let spans = element
            .regions
            .iter()
            .map(|r| Span {
                kind: r.kind,
                start: r.start,
                length: r.length,
                offset: match r.backing {
                    Backing::Image { offset, .. } => Some(offset),
                    Backing::None { .. } => None,
                },
            })
            .collect();
        AddressMap { spans, len: element.length }
    }

    /// Logical addresses are the file offsets: one region at 0 over the whole
    /// image, or no regions at all. The address column then has nothing to switch.
    pub fn is_identity(&self) -> bool {
        self.spans.is_empty() || self.spans.iter().all(|s| s.offset.is_none_or(|o| o == s.start))
    }

    pub fn spans(&self) -> &[Span] {
        &self.spans
    }

    /// The logical address of a file offset, if a region with bytes covers it.
    pub fn to_logical(&self, offset: u64) -> Option<u64> {
        if self.spans.is_empty() {
            return (offset < self.len).then_some(offset);
        }
        self.spans.iter().find_map(|s| {
            let o = s.offset?;
            (offset >= o && offset - o < s.length).then(|| s.start + (offset - o))
        })
    }

    /// The region that holds a logical address.
    pub fn region_of(&self, logical: u64) -> Option<&Span> {
        self.spans.iter().find(|s| logical >= s.start && logical - s.start < s.length)
    }

    /// The file offset of a logical address. Errors say why there is none:
    /// a region without bytes (RAM, I/O) or no region at all.
    pub fn to_file(&self, logical: u64) -> Result<u64, String> {
        if self.spans.is_empty() {
            return if logical < self.len { Ok(logical) } else { Err(format!("{logical:X} is past the end of the image")) };
        }
        match self.region_of(logical) {
            Some(Span { offset: Some(o), start, .. }) => {
                let at = o + (logical - start);
                if at < self.len { Ok(at) } else { Err(format!("{logical:X} lies past the end of the image")) }
            }
            Some(s) => Err(format!("{logical:X} is in {:?}, which has no bytes in the image", s.kind)),
            None => Err(format!("no region holds the address {logical:X}")),
        }
    }
}

/// The value at `at`, taken as an address in the cell's width and byte order.
/// 8-bit and float cells hold no pointer.
pub fn pointer_at(bytes: &[u8], at: usize, mode: DataMode) -> Result<u64, String> {
    if mode.width() == 1 || mode.is_float() {
        return Err("a pointer needs a 16-bit or 32-bit integer view (# or D changes the width)".into());
    }
    crate::decode(bytes, at, mode).map(|raw| raw as u64).ok_or_else(|| "the cell runs past the end of the image".into())
}

/// Where the pointer at `at` leads: the file offset of the address it holds.
pub fn follow(map: &AddressMap, bytes: &[u8], at: usize, mode: DataMode) -> Result<(u64, usize), String> {
    let target = pointer_at(bytes, at, mode)?;
    let off = map.to_file(target).map_err(|e| format!("the pointer {target:X} leads nowhere in the image: {e}"))?;
    Ok((target, off as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tricore() -> AddressMap {
        AddressMap::new(
            vec![
                Span { kind: RegionKind::Flash, start: 0x8000_0000, length: 0x1000, offset: Some(0) },
                Span { kind: RegionKind::Calibration, start: 0x8002_0000, length: 0x1000, offset: Some(0x1000) },
                Span { kind: RegionKind::Ram, start: 0xD000_0000, length: 0x1000, offset: None },
            ],
            0x2000,
        )
    }

    #[test]
    fn logical_and_file_addresses_translate_both_ways() {
        let m = tricore();
        assert!(!m.is_identity());
        assert_eq!(m.to_logical(0x10), Some(0x8000_0010));
        assert_eq!(m.to_logical(0x1010), Some(0x8002_0010));
        assert_eq!(m.to_logical(0x2000), None);
        assert_eq!(m.to_file(0x8002_0010), Ok(0x1010));
        assert!(m.to_file(0xD000_0004).unwrap_err().contains("Ram"));
        assert!(m.to_file(0x1234).unwrap_err().contains("no region"));
        let flat = AddressMap::new(vec![Span { kind: RegionKind::Flash, start: 0, length: 0x100, offset: Some(0) }], 0x100);
        assert!(flat.is_identity());
        assert_eq!(flat.to_file(0x20), Ok(0x20));
        assert!(AddressMap::new(Vec::new(), 0x10).to_file(0x10).is_err());
    }

    #[test]
    fn a_pointer_follows_in_the_view_width_and_byte_order() {
        let m = tricore();
        let mut bytes = vec![0u8; 0x2000];
        bytes[0x40..0x44].copy_from_slice(&0x8002_0010u32.to_le_bytes());
        bytes[0x50..0x54].copy_from_slice(&0x8002_0010u32.to_be_bytes());
        assert_eq!(follow(&m, &bytes, 0x40, DataMode::U32LoHi), Ok((0x8002_0010, 0x1010)));
        assert_eq!(follow(&m, &bytes, 0x50, DataMode::U32HiLo), Ok((0x8002_0010, 0x1010)));
        assert!(follow(&m, &bytes, 0x40, DataMode::U32HiLo).is_err(), "wrong byte order leads nowhere");
        assert!(follow(&m, &bytes, 0x40, DataMode::U8).unwrap_err().contains("16-bit or 32-bit"));
        assert!(follow(&m, &bytes, 0x40, DataMode::F32LoHi).is_err());
        assert!(follow(&m, &bytes, 0x1FFE, DataMode::U32HiLo).unwrap_err().contains("past the end"));
        // A 16-bit pointer in a flat image is a file offset.
        let flat = AddressMap::new(Vec::new(), 0x2000);
        bytes[0x60..0x62].copy_from_slice(&0x0123u16.to_be_bytes());
        assert_eq!(follow(&flat, &bytes, 0x60, DataMode::U16HiLo), Ok((0x123, 0x123)));
        bytes[0x70..0x74].copy_from_slice(&0xD000_0000u32.to_be_bytes());
        assert!(follow(&m, &bytes, 0x70, DataMode::U32HiLo).unwrap_err().contains("Ram"));
    }
}
