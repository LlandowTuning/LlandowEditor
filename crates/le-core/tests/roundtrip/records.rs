//! Intel HEX and Motorola S-record: a random image is written and read back.

use le_core::formats::{
    self, Block, FileFormat, FormatInfo, HexAddressing, HexStart, Layout, LineEnding, ReadOptions, SrecCount, SrecHeader, SrecInfo,
    SrecKind,
};

use crate::{Rng, cases};

/// Write, read back, and write again: the same bytes at the same addresses, and
/// the same file the second time. Returns the layout that was read.
fn round_trip(bytes: &[u8], layout: &Layout) -> Layout {
    let file = formats::write(bytes, layout).unwrap();
    let format = layout.format();
    let back = formats::read_as(format, &file, &ReadOptions::default()).unwrap();
    assert_eq!(back.bytes, bytes, "{layout:?}");
    assert_eq!((back.layout.base_address, &back.layout.blocks), (layout.base_address, &layout.blocks), "{layout:?}");
    assert_eq!(formats::detect(&file), format);
    assert_eq!(formats::write(&back.bytes, &back.layout).unwrap(), file, "second write, {layout:?}");
    // A file of one line has no line ending to show.
    if file.iter().filter(|&&b| b == b'\n').count() > 1 {
        assert_eq!(back.layout.line_ending, layout.line_ending);
    }
    back.layout
}

/// Where an image starts: anywhere below `limit`, mostly near the edges where
/// an address record or a wider address is needed.
fn base_below(rng: &mut Rng, limit: u64, len: u64) -> u32 {
    let top = limit - len;
    let near: Vec<u64> =
        [0, 0xFFF0, 0x1_0000, 0xF_FFF0, 0xFF_FFF0, 0x100_0000, 0x0800_0000, top].into_iter().filter(|&a| a <= top).collect();
    let at = match rng.below(3) {
        0 => rng.next_u64() % (top + 1),
        1 => rng.pick(&near),
        _ => rng.pick(&near).saturating_sub(rng.below(300) as u64),
    };
    at as u32
}

/// One or a few blocks of random bytes below `limit`; the gaps hold the fill byte.
fn image(rng: &mut Rng, limit: u64) -> (Vec<u8>, u32, Vec<Block>) {
    let mut lengths = vec![(1 + rng.below(700)) as u64];
    let mut gaps = Vec::new();
    for _ in 0..rng.below(3) {
        gaps.push((1 + rng.below(600)) as u64);
        lengths.push((1 + rng.below(200)) as u64);
    }
    let span: u64 = lengths.iter().chain(&gaps).sum::<u64>().min(limit);
    if span == limit {
        (lengths, gaps) = (vec![limit], Vec::new());
    }
    let base = base_below(rng, limit, span);
    let mut bytes = Vec::new();
    let mut blocks = Vec::new();
    for (i, &len) in lengths.iter().enumerate() {
        if i > 0 {
            bytes.resize(bytes.len() + gaps[i - 1] as usize, 0xFF);
        }
        blocks.push(Block { start: base + bytes.len() as u32, len: len as u32 });
        bytes.extend(rng.bytes(len as usize));
    }
    (bytes, base, blocks)
}

fn layout(rng: &mut Rng, format: FileFormat, base: u32, blocks: Vec<Block>) -> Layout {
    let mut l = Layout::new(format, base, 0);
    l.blocks = blocks;
    l.record_size = if rng.flag() { 1 + rng.below(255) as u8 } else { rng.pick(&[1, 16, 32, 255]) };
    l.line_ending = rng.pick(&[LineEnding::CrLf, LineEnding::Lf]);
    l
}

#[test]
fn intel_hex_reads_back_what_it_writes() {
    cases(0x3001, 600, |rng| {
        let (addressing, limit) =
            rng.pick(&[(HexAddressing::None, 0x1_0000u64), (HexAddressing::Segment, 0x10_0000), (HexAddressing::Linear, 1 << 32)]);
        // Sometimes past what the kind reaches: the writer then moves to linear.
        let widened = rng.below(8) == 0;
        let (bytes, base, blocks) = image(rng, if widened { 1 << 32 } else { limit });
        let mut l = layout(rng, FileFormat::IntelHex, base, blocks);
        let (cs, ip, eip) = (rng.u32() as u16, rng.u32() as u16, rng.u32());
        let start = rng.pick(&[None, Some(HexStart::Linear(eip)), Some(HexStart::Segment { cs, ip })]);
        let FormatInfo::IntelHex(info) = &mut l.info else { unreachable!() };
        (info.addressing, info.start) = (addressing, start);
        let FormatInfo::IntelHex(back) = round_trip(&bytes, &l).info else { panic!("not HEX") };
        assert_eq!(back.start, start);
        let top = u64::from(base) + bytes.len() as u64;
        assert_eq!(back.addressing, if top > limit { HexAddressing::Linear } else { addressing }, "up to {top:#X}");
    });
}

#[test]
fn s_records_read_back_what_they_write() {
    cases(0x3002, 600, |rng| {
        let kind = rng.pick(&[SrecKind::S1, SrecKind::S2, SrecKind::S3]);
        let widened = rng.below(8) == 0;
        let (bytes, base, blocks) = image(rng, if widened { 1 << 32 } else { kind.limit() });
        let mut l = layout(rng, FileFormat::SRecord, base, blocks);
        let header = rng.flag().then(|| {
            let len = rng.below(253);
            SrecHeader { address: rng.u32() as u16, data: rng.bytes(len) }
        });
        let count = rng.pick(&[None, Some(SrecCount::S5), Some(SrecCount::S6)]);
        let start = rng.flag().then(|| (u64::from(rng.u32()) % kind.limit()) as u32);
        l.info = FormatInfo::SRecord(SrecInfo { header: header.clone(), data_kind: kind, count, start });
        let FormatInfo::SRecord(back) = round_trip(&bytes, &l).info else { panic!("not S-record") };
        assert_eq!((back.header, back.count, back.start), (header, count, start));
        // The narrowest kind, not below the one asked for, that reaches it all.
        let top = (u64::from(base) + bytes.len() as u64).max(start.map_or(0, |s| u64::from(s) + 1));
        let want = [SrecKind::S1, SrecKind::S2, SrecKind::S3].into_iter().find(|k| *k >= kind && top <= k.limit()).unwrap();
        assert_eq!(back.data_kind, want, "up to {top:#X}");
    });
}

/// More records than a 16-bit count holds, and an image with no bytes at all.
#[test]
fn record_counts_and_empty_images() {
    let mut rng = Rng::for_case(0x3003, 0);
    let bytes = rng.bytes(0x1_0001);
    let mut l = Layout::new(FileFormat::SRecord, 0x1234, bytes.len() as u32);
    l.record_size = 1;
    let FormatInfo::SRecord(back) = round_trip(&bytes, &l).info else { panic!("not S-record") };
    assert_eq!(back.count, Some(SrecCount::S6), "an S5 count of 65,537 records moves to S6");
    for format in [FileFormat::IntelHex, FileFormat::SRecord] {
        let empty = Layout::new(format, 0, 0);
        let back = formats::read_as(format, &formats::write(&[], &empty).unwrap(), &ReadOptions::default()).unwrap();
        assert!(back.bytes.is_empty() && back.layout.blocks.is_empty() && back.layout.base_address == 0);
    }
}
