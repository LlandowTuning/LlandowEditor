//! A rough guess at what each part of an image holds (SPEC3 HEX-10): empty
//! fill, data tables or code. It colours the overview bar and is a visual hint
//! only; nothing else relies on it.
//!
//! The second half builds the Overview window's picture: the whole file at a
//! fixed number of bytes per pixel, each pixel coloured by what its bytes are
//! (defined maps by cell width, recognised maps, likely data, code, fill and
//! random-looking areas), and marked where it holds changed bytes.

use std::ops::Range;

use crate::maps::{Origin, Pack};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// One repeated byte, such as 00 or FF.
    Empty,
    /// Neighbouring values are close: tables, maps, curves.
    Data,
    /// Everything else; mostly code.
    Code,
}

/// Bytes per classified block.
pub const BLOCK: usize = 256;

/// One class per `BLOCK` bytes (the last block may be shorter).
pub fn classify(bytes: &[u8]) -> Vec<Class> {
    bytes.chunks(BLOCK).map(classify_block).collect()
}

fn classify_block(b: &[u8]) -> Class {
    if b.iter().all(|&x| x == b[0]) {
        return Class::Empty;
    }
    // Mean step between neighbours, read as 8-bit and as 16-bit either way round.
    let n = b.len();
    let step8 = b.windows(2).map(|w| w[0].abs_diff(w[1]) as u32).sum::<u32>() as f32 / (n.max(2) - 1) as f32 / 255.0;
    let words = n / 2;
    let step16 = |hilo: bool| {
        let word =
            |i: usize| if hilo { u16::from_be_bytes([b[2 * i], b[2 * i + 1]]) } else { u16::from_le_bytes([b[2 * i], b[2 * i + 1]]) };
        if words < 2 {
            return 1.0;
        }
        (1..words).map(|i| word(i).abs_diff(word(i - 1)) as u64).sum::<u64>() as f32 / (words - 1) as f32 / 65535.0
    };
    let smooth = step8.min(step16(true)).min(step16(false));
    if smooth < 0.06 { Class::Data } else { Class::Code }
}

/// What a block of 256 bytes looks like, a step finer than [`Class`]: code
/// that looks random (compressed, encrypted, checksums, keys) is told apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Empty,
    Data,
    Code,
    /// Bytes spread almost evenly over all 256 values.
    Unknown,
}

/// One [`Area`] per block, from the classes [`classify`] gave for these bytes.
pub fn areas(bytes: &[u8], classes: &[Class]) -> Vec<Area> {
    bytes
        .chunks(BLOCK)
        .zip(classes)
        .map(|(b, c)| match c {
            Class::Empty => Area::Empty,
            Class::Data => Area::Data,
            Class::Code if looks_random(b) => Area::Unknown,
            Class::Code => Area::Code,
        })
        .collect()
}

/// Shannon entropy above 7.1 bits a byte. 256 random bytes come to about 7.2
/// (a short sample never reaches 8); machine code rarely passes 6.8, because
/// some opcodes and registers are far more common than others.
fn looks_random(b: &[u8]) -> bool {
    if b.len() < BLOCK {
        return false;
    }
    let mut n = [0u32; 256];
    for &x in b {
        n[x as usize] += 1;
    }
    let len = b.len() as f64;
    let bits: f64 = n
        .iter()
        .filter(|&&c| c > 0)
        .map(|&c| {
            let p = c as f64 / len;
            -p * p.log2()
        })
        .sum();
    bits > 7.1
}

/// What a pixel of the Overview picture shows, in the legend's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Values or memory axes of a map defined in an enabled user pack, by cell width.
    Map8,
    Map16,
    Map32,
    /// Looks like tables (the classifier's data guess), with no map defined there.
    Possible,
    /// A map from an enabled pack that was imported, found by a scan, read from a
    /// library or from family detection (any origin but the user's own).
    Recognised,
    /// Fill: one byte value repeated (00, FF ...).
    Empty,
    Code,
    /// Random-looking bytes, or the classes are not worked out yet.
    Unknown,
}

impl Kind {
    pub const ALL: [Kind; 8] =
        [Kind::Map8, Kind::Map16, Kind::Map32, Kind::Possible, Kind::Recognised, Kind::Empty, Kind::Code, Kind::Unknown];

    fn of_area(a: Area) -> Kind {
        match a {
            Area::Empty => Kind::Empty,
            Area::Data => Kind::Possible,
            Area::Code => Kind::Code,
            Area::Unknown => Kind::Unknown,
        }
    }

    fn of_width(width: usize) -> Kind {
        match width {
            1 => Kind::Map8,
            2 => Kind::Map16,
            _ => Kind::Map32,
        }
    }
}

/// The bytes of one map's values or one of its memory axes, for the picture.
#[derive(Clone, Debug, PartialEq)]
pub struct MapSpan {
    pub range: Range<usize>,
    /// Bytes per cell.
    pub width: usize,
    /// From a pack whose origin is not the user's.
    pub recognised: bool,
}

/// Every map's values and memory axes in the enabled packs.
pub fn map_spans<'a>(packs: impl IntoIterator<Item = (&'a Pack, bool)>) -> Vec<MapSpan> {
    let mut out = Vec::new();
    for (pack, enabled) in packs {
        if !enabled {
            continue;
        }
        let recognised = pack.origin != Origin::User;
        for m in &pack.maps {
            out.push(MapSpan { range: m.extent(), width: m.width(), recognised });
            for (axis, len) in [(&m.x_axis, m.columns), (&m.y_axis, m.rows)] {
                if let (Some(range), Some(view)) = (axis.extent(len as usize), axis.view()) {
                    out.push(MapSpan { range, width: view.mode.width(), recognised });
                }
            }
            for dir in [crate::maps::AxisDir::X, crate::maps::AxisDir::Y] {
                let axis = m.axis(dir);
                if axis.stride != 0
                    && let Some(view) = axis.view()
                {
                    out.extend(m.axis_ranges(dir).into_iter().map(|range| MapSpan { range, width: view.mode.width(), recognised }));
                }
            }
        }
    }
    out
}

/// The smallest power of two of bytes per pixel that fits `len` bytes into
/// `pixels` pixels.
pub fn fit_bytes_per_px(len: usize, pixels: usize) -> usize {
    let need = len.div_ceil(pixels.max(1)).max(1);
    need.next_power_of_two()
}

/// One pixel of the picture: what it shows, and whether any of its bytes changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pixel {
    pub kind: Kind,
    pub changed: bool,
}

/// The whole file as pixels of `bytes_per_px` bytes each, first byte first.
///
/// Without a map, a pixel takes the area most of its bytes are in (`areas` is
/// one entry per [`BLOCK`]; empty while it is being worked out, which shows as
/// [`Kind::Unknown`]). A pixel that holds any byte of a map takes the map's
/// kind, so even a single value stays visible; where maps overlap a user
/// map wins over a recognised one, then the wider one. `changed` is the
/// changed runs against the original, ascending.
pub fn picture(len: usize, bytes_per_px: usize, areas: &[Area], maps: &[MapSpan], changed: &[Range<usize>]) -> Vec<Pixel> {
    let bpp = bytes_per_px.max(1);
    let n = len.div_ceil(bpp);
    let mut out: Vec<Pixel> = (0..n)
        .map(|p| {
            let (a, b) = (p * bpp, ((p + 1) * bpp).min(len));
            let (first, last) = (a / BLOCK, (b - 1) / BLOCK);
            let kind = if areas.len() <= last {
                Kind::Unknown
            } else if first == last {
                Kind::of_area(areas[first])
            } else {
                let mut count = [0usize; 4];
                for area in &areas[first..=last] {
                    count[*area as usize] += 1;
                }
                let best = (0..4).max_by_key(|&i| (count[i], std::cmp::Reverse(i))).unwrap();
                Kind::of_area([Area::Empty, Area::Data, Area::Code, Area::Unknown][best])
            };
            Pixel { kind, changed: false }
        })
        .collect();
    // Recognised first, then user maps by width, each painting over the last.
    let mut order: Vec<&MapSpan> = maps.iter().filter(|m| m.range.start < m.range.end && m.range.start < len).collect();
    order.sort_by_key(|m| (!m.recognised, m.width));
    for m in order {
        let kind = if m.recognised { Kind::Recognised } else { Kind::of_width(m.width) };
        for px in &mut out[m.range.start / bpp..=(m.range.end.min(len) - 1) / bpp] {
            px.kind = kind;
        }
    }
    for r in changed {
        if r.start < r.end && r.start < len {
            for px in &mut out[r.start / bpp..=(r.end.min(len) - 1) / bpp] {
                px.changed = true;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_tables_and_noise_are_told_apart() {
        let mut img = vec![0xFFu8; BLOCK];
        img.extend((0..BLOCK).map(|i| (i / 4) as u8)); // an 8-bit ramp
        img.extend((0..BLOCK / 2).flat_map(|i| (1000 + i as u16 * 7).to_be_bytes())); // 16-bit table
        let mut x = 12345u32;
        img.extend((0..BLOCK).map(|_| {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (x >> 16) as u8
        }));
        img.extend([0u8; 10]);
        assert_eq!(classify(&img), vec![Class::Empty, Class::Data, Class::Data, Class::Code, Class::Empty]);
    }

    fn span(range: Range<usize>, width: usize, recognised: bool) -> MapSpan {
        MapSpan { range, width, recognised }
    }

    #[test]
    fn maps_are_coloured_by_width_and_origin() {
        let areas = vec![Area::Code; 4]; // 1 KiB
        let maps = [span(0..64, 1, false), span(128..256, 2, false), span(256..264, 4, false), span(512..600, 2, true)];
        let px = picture(1024, 64, &areas, &maps, &[]);
        let kinds: Vec<Kind> = px.iter().map(|p| p.kind).collect();
        use Kind::*;
        assert_eq!(
            kinds,
            vec![Map8, Code, Map16, Map16, Map32, Code, Code, Code, Recognised, Recognised, Code, Code, Code, Code, Code, Code]
        );
        assert!(px.iter().all(|p| !p.changed));
    }

    #[test]
    fn a_user_map_wins_over_a_recognised_one_and_a_tiny_map_still_shows() {
        let areas = vec![Area::Empty; 4];
        let maps = [span(10..12, 2, false), span(0..256, 1, true)];
        let px = picture(1024, 256, &areas, &maps, &[]);
        assert_eq!(px[0].kind, Kind::Map16, "the user map is painted last");
        assert_eq!(px[1].kind, Kind::Empty);
        // A single 8-bit value in a 256-byte pixel.
        let px = picture(1024, 256, &areas, &[span(700..701, 1, false)], &[]);
        assert_eq!(px[2].kind, Kind::Map8);
    }

    #[test]
    fn empty_data_code_and_random_areas_come_from_the_classifier() {
        let mut img = vec![0xFFu8; BLOCK];
        img.extend((0..BLOCK).map(|i| (i / 4) as u8));
        // Code-like: a few common opcodes and registers.
        img.extend((0..BLOCK).map(|i| [0x3C, 0x00, 0xF0, 0x91, 0x3C, 0x02, 0xDA, 0x00][i % 8] ^ ((i / 8) as u8 & 3)));
        let mut x = 12345u32;
        img.extend((0..BLOCK).map(|_| {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (x >> 16) as u8
        }));
        let classes = classify(&img);
        let a = areas(&img, &classes);
        assert_eq!(a, vec![Area::Empty, Area::Data, Area::Code, Area::Unknown]);
        let px = picture(img.len(), BLOCK, &a, &[], &[]);
        let kinds: Vec<Kind> = px.iter().map(|p| p.kind).collect();
        assert_eq!(kinds, vec![Kind::Empty, Kind::Possible, Kind::Code, Kind::Unknown]);
        // Not worked out yet: unknown everywhere.
        assert!(picture(img.len(), BLOCK, &[], &[], &[]).iter().all(|p| p.kind == Kind::Unknown));
        // Several blocks to a pixel: the most common area wins.
        let px = picture(4 * BLOCK, 4 * BLOCK, &[Area::Code, Area::Empty, Area::Empty, Area::Data], &[], &[]);
        assert_eq!(px[0].kind, Kind::Empty);
    }

    #[test]
    fn only_enabled_packs_count_and_origin_decides_recognised() {
        use crate::DataMode;
        use crate::maps::{AxisSource, MapDef};
        let mut mine = Pack::new("Mine", Origin::User);
        let mut m = MapDef::new("KF", "e", 0x100, 4, 2, DataMode::U16HiLo);
        m.x_axis.source =
            AxisSource::Memory { address: 0x80, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
        mine.maps.push(m);
        let mut found = Pack::new("Scan", Origin::Scan);
        found.maps.push(MapDef::new("X", "e", 0x200, 1, 1, DataMode::U32LoHi));
        let mut off = Pack::new("Off", Origin::User);
        off.maps.push(MapDef::new("Y", "e", 0x300, 8, 1, DataMode::U8));
        let spans = map_spans([(&mine, true), (&found, true), (&off, false)]);
        assert_eq!(spans, vec![span(0x100..0x110, 2, false), span(0x80..0x84, 1, false), span(0x200..0x204, 4, true)]);
        let px = picture(0x400, 0x10, &[Area::Code; 4], &spans, &[]);
        assert_eq!(px[0x10].kind, Kind::Map16);
        assert_eq!(px[0x8].kind, Kind::Map8);
        assert_eq!(px[0x20].kind, Kind::Recognised);
        assert_eq!(px[0x30].kind, Kind::Code, "the disabled pack's map is not shown");
    }

    #[test]
    fn changed_bytes_mark_their_pixels_and_fit_rounds_to_a_power_of_two() {
        let px = picture(1000, 100, &[Area::Code; 4], &[], &[150..151, 390..420, 999..1000]);
        let marked: Vec<usize> = px.iter().enumerate().filter(|(_, p)| p.changed).map(|(i, _)| i).collect();
        assert_eq!(marked, vec![1, 3, 4, 9]);
        assert_eq!(px.len(), 10);
        assert_eq!(fit_bytes_per_px(4 * 1024 * 1024, 32_768), 128);
        assert_eq!(fit_bytes_per_px(4 * 1024 * 1024 + 1, 32_768), 256);
        assert_eq!(fit_bytes_per_px(10, 1000), 1);
        assert_eq!(fit_bytes_per_px(0, 0), 1);
    }
}
