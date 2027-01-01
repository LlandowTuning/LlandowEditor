//! SPEC3 §9: Intel HEX and S-record in and out.
//! Hand-written sample files read to the expected image; every record type is
//! covered; written files read back to the same bytes and layout, and files
//! this module wrote come back byte for byte.

use le_core::formats::{
    self, Block, FileFormat, FormatInfo, HexAddressing, HexInfo, HexStart, Layout, LineEnding, ReadOptions, SrecCount, SrecHeader,
    SrecInfo, SrecKind,
};

fn opts() -> ReadOptions {
    ReadOptions::default()
}

fn hex_info(l: &Layout) -> HexInfo {
    match &l.info {
        FormatInfo::IntelHex(h) => *h,
        other => panic!("not HEX: {other:?}"),
    }
}

fn srec_info(l: &Layout) -> SrecInfo {
    match &l.info {
        FormatInfo::SRecord(s) => s.clone(),
        other => panic!("not S-record: {other:?}"),
    }
}

/// Write and read back: same bytes and layout, and writing again gives the
/// same file.
fn round_trip(bytes: &[u8], layout: &Layout) -> Vec<u8> {
    let file = formats::write(bytes, layout).unwrap();
    let back = formats::read_as(layout.format(), &file, &ReadOptions { fill: layout.fill, ..opts() }).unwrap();
    assert_eq!(back.bytes, bytes);
    assert_eq!(&back.layout, layout);
    assert_eq!(formats::write(&back.bytes, &back.layout).unwrap(), file, "second write is byte-identical");
    file
}

// ---------------------------------------------------------------- Intel HEX

const WIKI_HEX: &str = "\
:10010000214601360121470136007EFE09D2190140
:100110002146017E17C20001FF5F16002148011928
:10012000194E79234623965778239EDA3F01B2CAA7
:100130003F0156702B5E712B722B732146013421C7
:00000001FF
";

#[test]
fn hex_type_00_and_01_read_to_flat_image() {
    let img = formats::read(WIKI_HEX.as_bytes(), &opts()).unwrap();
    assert_eq!(img.layout.format(), FileFormat::IntelHex);
    assert_eq!(img.layout.base_address, 0x100);
    assert_eq!(img.layout.blocks, vec![Block { start: 0x100, len: 0x40 }]);
    assert_eq!(img.layout.record_size, 16);
    assert_eq!(img.layout.line_ending, LineEnding::Lf);
    assert_eq!(hex_info(&img.layout), HexInfo { addressing: HexAddressing::None, start: None });
    assert_eq!(&img.bytes[..4], &[0x21, 0x46, 0x01, 0x36]);
    assert_eq!(&img.bytes[0x3C..], &[0x46, 0x01, 0x34, 0x21]);
    // Our writer uses upper case and the file's own line ending: identical.
    assert_eq!(formats::write(&img.bytes, &img.layout).unwrap(), WIKI_HEX.as_bytes());
}

#[test]
fn hex_type_04_and_05_with_a_gap() {
    let text = "\
:020000040800F2\r
:0400000001020304F2\r
:04001000AABBCCDDDE\r
:0400000508000000EF\r
:00000001FF\r
";
    let img = formats::read(text.as_bytes(), &opts()).unwrap();
    let l = &img.layout;
    assert_eq!(l.base_address, 0x0800_0000);
    assert_eq!(l.blocks, vec![Block { start: 0x0800_0000, len: 4 }, Block { start: 0x0800_0010, len: 4 }]);
    assert_eq!(l.gaps(), vec![Block { start: 0x0800_0004, len: 12 }]);
    assert_eq!(l.line_ending, LineEnding::CrLf);
    assert_eq!(hex_info(l), HexInfo { addressing: HexAddressing::Linear, start: Some(HexStart::Linear(0x0800_0000)) });
    let mut want = vec![1, 2, 3, 4];
    want.extend([0xFF; 12]);
    want.extend([0xAA, 0xBB, 0xCC, 0xDD]);
    assert_eq!(img.bytes, want);
    // Written back: the same text (records already 4 bytes, the longest).
    assert_eq!(formats::write(&img.bytes, l).unwrap(), text.as_bytes());
    // A different fill byte only changes the gap.
    let zero = formats::read(text.as_bytes(), &ReadOptions { fill: 0, ..opts() }).unwrap();
    assert_eq!(&zero.bytes[4..16], &[0; 12]);
}

#[test]
fn hex_type_02_and_03_segment_addressing() {
    let text = ":020000021000EC\n:020000001122CB\n:0400000312345678E5\n:00000001FF\n";
    let img = formats::read(text.as_bytes(), &opts()).unwrap();
    assert_eq!(img.layout.base_address, 0x1_0000);
    assert_eq!(img.bytes, vec![0x11, 0x22]);
    assert_eq!(
        hex_info(&img.layout),
        HexInfo { addressing: HexAddressing::Segment, start: Some(HexStart::Segment { cs: 0x1234, ip: 0x5678 }) }
    );
    assert_eq!(formats::write(&img.bytes, &img.layout).unwrap(), text.as_bytes());
}

#[test]
fn hex_segment_record_wraps_inside_its_segment() {
    // Segment 0x0000, offset 0xFFFF, 2 bytes: the second byte lands at 0x0000.
    let text = ":02FFFF00AABB9B\n:00000001FF\n";
    let img = formats::read(text.as_bytes(), &opts()).unwrap();
    // No 02 record, so no wrap: 16-bit addressing simply continues.
    assert_eq!(img.layout.base_address, 0xFFFF);
    let text = ":020000020000FC\n:02FFFF00AABB9B\n:00000001FF\n";
    let img = formats::read(text.as_bytes(), &opts()).unwrap();
    assert_eq!(img.layout.base_address, 0);
    assert_eq!(img.layout.blocks, vec![Block { start: 0, len: 1 }, Block { start: 0xFFFF, len: 1 }]);
    assert_eq!(img.bytes[0], 0xBB);
    assert_eq!(img.bytes[0xFFFF], 0xAA);
}

#[test]
fn hex_records_out_of_order_and_lower_case() {
    let text = ":0400100005060708d2\n:0400000001020304f2\n:00000001ff\n";
    let img = formats::read(text.as_bytes(), &opts()).unwrap();
    assert_eq!(img.layout.base_address, 0);
    assert_eq!(&img.bytes[..4], &[1, 2, 3, 4]);
    assert_eq!(&img.bytes[0x10..], &[5, 6, 7, 8]);
}

#[test]
fn hex_errors_carry_line_and_reason() {
    let e = |t: &str| formats::read_ihex(t.as_bytes(), &opts()).unwrap_err();
    let err = e(":0400000001020304F3\n:00000001FF\n");
    assert_eq!(err.line, 1);
    assert!(err.reason.contains("checksum is F3, should be F2"), "{err}");
    assert_eq!(e("\n:0500000001020304F2\n:00000001FF\n").line, 2, "byte count disagrees");
    assert_eq!(e(":0400000001020304F2\n").line, 0, "missing EOF");
    assert!(e(":00000001FF\n:0400000001020304F2\n").reason.contains("after the end-of-file"));
    assert!(e(":0000000AF6\n:00000001FF\n").reason.contains("unknown record type 0A"));
    assert!(e(":0400000001020Z04F2\n:00000001FF\n").reason.contains("not a hex digit"));
    assert!(e(":0100000400FB\n:00000001FF\n").reason.contains("must hold 2"));
    assert!(e("0400000001020304F2\n:00000001FF\n").reason.contains("':'"));
    // Overlap with different data: reported at the later line and the address.
    let err = e(":0400000001020304F2\n:0100020009F4\n:00000001FF\n");
    assert_eq!((err.line, err.address), (2, Some(2)));
    // The same data twice is fine.
    assert!(formats::read_ihex(b":0400000001020304F2\n:0100020003FA\n:00000001FF\n", &opts()).is_ok());
    // Records 4 GB apart do not allocate 4 GB.
    let err = e(":020000040000FA\n:0100000001FE\n:02000004FFFFFC\n:0100000001FE\n:00000001FF\n");
    assert!(err.reason.contains("limit"), "{err}");
    assert_eq!(err.line, 4);
}

#[test]
fn hex_round_trips_and_crosses_64k_windows() {
    let bytes: Vec<u8> = (0..0x3_0000u32).map(|i| (i * 7 + 3) as u8).collect();
    let mut layout = Layout::new(FileFormat::IntelHex, 0x8000_FFF0, bytes.len() as u32);
    layout.info = FormatInfo::IntelHex(HexInfo { addressing: HexAddressing::Linear, start: Some(HexStart::Linear(0x8000_0000)) });
    layout.record_size = 32;
    let file = round_trip(&bytes, &layout);
    let text = String::from_utf8(file).unwrap();
    assert!(text.starts_with(":020000048000"));
    assert!(text.contains(":020000048001"), "a new 04 record opens each 64 KiB window");
    // The record before the boundary is cut short, so none crosses it.
    assert!(text.contains(":10FFF000"));
    // Segment addressing, sparse, LF.
    let mut layout = Layout::new(FileFormat::IntelHex, 0x1_FFF0, 0);
    layout.blocks = vec![Block { start: 0x1_FFF0, len: 0x20 }, Block { start: 0x2_1000, len: 3 }];
    layout.line_ending = LineEnding::Lf;
    layout.info = FormatInfo::IntelHex(HexInfo { addressing: HexAddressing::Segment, start: Some(HexStart::Segment { cs: 1, ip: 2 }) });
    let mut bytes = vec![0xFF; layout.span() as usize];
    bytes[..0x20].fill(0x5A);
    bytes[0x1010..].copy_from_slice(&[1, 2, 3]);
    round_trip(&bytes, &layout);
    // Empty image: just the end record.
    let empty = Layout::new(FileFormat::IntelHex, 0, 0);
    assert_eq!(formats::write(&[], &empty).unwrap(), b":00000001FF\r\n");
    assert!(formats::read(b":00000001FF\r\n", &opts()).unwrap().bytes.is_empty());
}

#[test]
fn hex_without_extended_records_widens_when_needed() {
    let mut layout = Layout::new(FileFormat::IntelHex, 0xFFF8, 16);
    layout.info = FormatInfo::IntelHex(HexInfo { addressing: HexAddressing::None, start: None });
    let file = formats::write(&[7; 16], &layout).unwrap();
    let back = formats::read(&file, &opts()).unwrap();
    assert_eq!(back.bytes, vec![7; 16]);
    assert_eq!(back.layout.blocks, layout.blocks);
    assert_eq!(hex_info(&back.layout).addressing, HexAddressing::Linear);
}

// ---------------------------------------------------------------- S-record

const WIKI_SREC: &str = "\
S00F000068656C6C6F202020202000003C
S11F00007C0802A6900100049421FFF07C6C1B787C8C23783C6000003863000026
S11F001C4BFFFFE5398000007D83637880010014382100107C0803A64E800020E9
S111003848656C6C6F20776F726C642E0A0042
S5030003F9
S9030000FC
";

#[test]
fn srec_s0_s1_s5_s9_read_to_flat_image() {
    let img = formats::read(WIKI_SREC.as_bytes(), &opts()).unwrap();
    let l = &img.layout;
    assert_eq!(l.format(), FileFormat::SRecord);
    assert_eq!(l.base_address, 0);
    assert_eq!(l.blocks, vec![Block { start: 0, len: 0x46 }]);
    assert_eq!(l.record_size, 0x1C);
    assert_eq!(l.header_text().as_deref(), Some("hello     \0\0"));
    assert_eq!(
        srec_info(l),
        SrecInfo {
            header: Some(SrecHeader { address: 0, data: b"hello     \0\0".to_vec() }),
            data_kind: SrecKind::S1,
            count: Some(SrecCount::S5),
            start: Some(0),
        }
    );
    assert_eq!(&img.bytes[0x38..], b"Hello world.\n\0");
    assert_eq!(l.extension(), "s19");
    assert_eq!(formats::write(&img.bytes, l).unwrap(), WIKI_SREC.as_bytes());
}

#[test]
fn srec_s2_s6_s8() {
    // S2 at 0x123456, 2 bytes; S6 count 1; S8 start 0x123456.
    let fixed = "S2061234560A0B48\nS604000001FA\nS8041234565F\n";
    let img = formats::read(fixed.as_bytes(), &opts()).unwrap();
    assert_eq!(img.layout.base_address, 0x12_3456);
    assert_eq!(img.bytes, vec![0x0A, 0x0B]);
    assert_eq!(
        srec_info(&img.layout),
        SrecInfo { header: None, data_kind: SrecKind::S2, count: Some(SrecCount::S6), start: Some(0x12_3456) }
    );
    assert_eq!(formats::write(&img.bytes, &img.layout).unwrap(), fixed.as_bytes());
}

#[test]
fn srec_s3_s7_with_gap_and_no_count() {
    let text = "S30780000000112245\nS307800000103344F1\nS705800000007A\n";
    let img = formats::read(text.as_bytes(), &opts()).unwrap();
    let l = &img.layout;
    assert_eq!(l.base_address, 0x8000_0000);
    assert_eq!(l.gaps(), vec![Block { start: 0x8000_0002, len: 14 }]);
    assert_eq!(img.bytes.len(), 0x12);
    assert_eq!(&img.bytes[..3], &[0x11, 0x22, 0xFF]);
    assert_eq!(srec_info(l), SrecInfo { header: None, data_kind: SrecKind::S3, count: None, start: Some(0x8000_0000) });
    assert_eq!(formats::write(&img.bytes, l).unwrap(), text.as_bytes());
}

#[test]
fn srec_errors_carry_line_and_reason() {
    let e = |t: &str| formats::read_srec(t.as_bytes(), &opts()).unwrap_err();
    let err = e("S00600004844521C\n");
    assert_eq!(err.line, 1);
    assert!(err.reason.contains("checksum is 1C, should be 1B"), "{err}");
    assert!(e("S1130000\n").reason.contains("byte count"));
    assert!(e("S4030000FC\n").reason.contains("unknown record type S4"));
    assert_eq!(e("S1050000AABB95\nS5030002FA\n").line, 2, "count disagrees");
    assert!(e("S9030000FC\nS1050000AABB95\n").reason.contains("after the termination"));
    assert!(e("S10200FD\n").reason.contains("at least 3"));
    assert!(e("X1050000AABB95\n").reason.contains("'S'"));
    let err = e("S1050000AABB95\nS104000111E9\n");
    assert_eq!((err.line, err.address), (2, Some(1)));
}

#[test]
fn srec_round_trips_and_widens_kind() {
    let bytes: Vec<u8> = (0..5000u32).map(|i| (i ^ (i >> 3)) as u8).collect();
    let mut layout = Layout::new(FileFormat::SRecord, 0x00FF_F000, bytes.len() as u32);
    layout.info = FormatInfo::SRecord(SrecInfo {
        header: Some(SrecHeader { address: 0, data: b"LlandowEditor test".to_vec() }),
        data_kind: SrecKind::S2,
        count: Some(SrecCount::S5),
        start: Some(0x00FF_F000),
    });
    layout.record_size = 20;
    // Data runs past 16 MiB, so S2 must become S3.
    let file = formats::write(&bytes, &layout).unwrap();
    let back = formats::read(&file, &opts()).unwrap();
    assert_eq!(back.bytes, bytes);
    assert_eq!(srec_info(&back.layout).data_kind, SrecKind::S3);
    assert!(String::from_utf8(file).unwrap().lines().last().unwrap().starts_with("S7"));
    // Already S3: full identity.
    layout.info = FormatInfo::SRecord(SrecInfo { data_kind: SrecKind::S3, ..srec_info(&layout) });
    round_trip(&bytes, &layout);
    // Sparse S1, LF, no header, no count, no termination.
    let mut layout = Layout::new(FileFormat::SRecord, 0x10, 0);
    layout.blocks = vec![Block { start: 0x10, len: 5 }, Block { start: 0x100, len: 40 }];
    layout.line_ending = LineEnding::Lf;
    layout.info = FormatInfo::SRecord(SrecInfo { header: None, data_kind: SrecKind::S1, count: None, start: None });
    let mut bytes = vec![0x3C; layout.span() as usize];
    bytes[5..0xF0].fill(layout.fill);
    round_trip(&bytes, &layout);
}

// ---------------------------------------------------------------- cross-format

#[test]
fn binary_round_trip_and_conversion() {
    let raw: Vec<u8> = (0..300u32).map(|i| (i * 13) as u8).collect();
    assert_eq!(formats::detect(&raw), FileFormat::Binary);
    let img = formats::read(&raw, &opts()).unwrap();
    assert_eq!(img.layout.format(), FileFormat::Binary);
    assert_eq!(img.layout.blocks, vec![Block { start: 0, len: 300 }]);
    assert_eq!(formats::write(&img.bytes, &img.layout).unwrap(), raw);

    // HEX → S-record → HEX keeps every byte and address.
    let hex = formats::read(WIKI_HEX.as_bytes(), &opts()).unwrap();
    let s = formats::write_as(FileFormat::SRecord, &hex.bytes, &hex.layout).unwrap();
    let from_s = formats::read(&s, &opts()).unwrap();
    assert_eq!(from_s.bytes, hex.bytes);
    assert_eq!(from_s.layout.blocks, hex.layout.blocks);
    let h2 = formats::write_as(FileFormat::IntelHex, &from_s.bytes, &from_s.layout).unwrap();
    let back = formats::read(&h2, &opts()).unwrap();
    assert_eq!((back.bytes, back.layout.blocks), (hex.bytes.clone(), hex.layout.blocks.clone()));

    // A sparse file exported as .bin writes the gaps as filled.
    let sparse = formats::read(b"S1050000AABB95\nS1050010CCDD41\n", &opts()).unwrap();
    let bin = formats::write_as(FileFormat::Binary, &sparse.bytes, &sparse.layout).unwrap();
    assert_eq!(bin.len(), 0x12);
    // make_dense writes the gap bytes into HEX too.
    let mut dense = sparse.layout.clone();
    dense.make_dense();
    let back = formats::read(&formats::write(&sparse.bytes, &dense).unwrap(), &opts()).unwrap();
    assert_eq!(back.layout.blocks, vec![Block { start: 0, len: 0x12 }]);
    assert_eq!(back.bytes, sparse.bytes);
}

#[test]
fn layout_survives_json() {
    let img = formats::read(WIKI_SREC.as_bytes(), &opts()).unwrap();
    let json = serde_json::to_string(&img.layout).unwrap();
    let back: Layout = serde_json::from_str(&json).unwrap();
    assert_eq!(back, img.layout);
}

#[test]
fn writer_refuses_a_layout_that_does_not_fit_the_bytes() {
    let layout = Layout::new(FileFormat::IntelHex, 0, 10);
    assert!(formats::write(&[0; 9], &layout).is_err());
    let mut l = Layout::new(FileFormat::SRecord, 0, 0);
    l.blocks = vec![Block { start: 0, len: 4 }, Block { start: 4, len: 4 }];
    assert!(formats::write(&[0; 8], &l).is_err(), "touching blocks");
}
