use super::*;
use crate::edit::History;

fn sum8() -> Algorithm {
    Algorithm::Sum(SumSpec::new(1, 8, Complement::None, Order::Big))
}

fn crc32() -> Algorithm {
    Algorithm::Crc(CRC_PRESETS.iter().find(|(n, ..)| *n == "CRC-32/ISO-HDLC").unwrap().1)
}

fn at(offset: u64, order: Order) -> Storage {
    Storage { offset, order, with_complement: false }
}

/// "123456789" at 0x10, its CRC-32 at 0x20 LoHi, a sum at 0x30.
fn image() -> Vec<u8> {
    let mut b = vec![0u8; 0x40];
    b[0x10..0x19].copy_from_slice(b"123456789");
    b
}

#[test]
fn verify_reads_the_stored_value_in_its_byte_order() {
    let mut bytes = image();
    bytes[0x20..0x24].copy_from_slice(&0xCBF4_3926u32.to_le_bytes());
    let blocks = vec![
        Block::new("crc", crc32(), vec![0x10..0x19], at(0x20, Order::Little)),
        Block::new("crc hilo", crc32(), vec![0x10..0x19], at(0x20, Order::Big)),
    ];
    let r = verify(&blocks, &bytes, Original::default(), &Registry::empty());
    assert_eq!(r[0].status, Status::Verified);
    assert_eq!(r[1].status, Status::Invalid { stored: vec![0x26, 0x39, 0xF4, 0xCB], expected: vec![0xCB, 0xF4, 0x39, 0x26] });
    assert_eq!(Summary::of(&r).label(), "1 wrong");
}

#[test]
fn correct_proposes_the_bytes_and_one_undo_puts_them_back() {
    let blocks = vec![
        Block::new("crc", crc32(), vec![0x10..0x19], at(0x20, Order::Little)),
        Block::new("sum", sum8(), vec![0x10..0x19], at(0x30, Order::Big)),
    ];
    let mut img = Image::new(image());
    let before = img.data().to_vec();
    let reg = Registry::empty();
    assert_eq!(Summary::of(&verify(&blocks, img.data(), Original::default(), &reg)).wrong, 2);

    let (p, refused) = propose_correction(&blocks, &img, Original::default(), &reg);
    assert!(refused.is_empty());
    assert_eq!(img.data(), &before[..], "proposing writes nothing");
    assert_eq!(p.patches.len(), 2);
    assert_eq!(p.patches[0].offset, 0x20);
    assert_eq!(p.patches[0].after, 0xCBF4_3926u32.to_le_bytes());
    assert_eq!(p.patches[1].after, vec![0xDD]);

    let mut h = History::default();
    h.apply(&mut img, p);
    assert!(Summary::of(&verify(&blocks, img.data(), Original::default(), &reg)).all_ok());
    // A correct file needs nothing.
    assert!(propose_correction(&blocks, &img, Original::default(), &reg).0.is_empty());
    h.undo(&mut img).unwrap();
    assert_eq!(img.data(), &before[..], "one undo step");
}

#[test]
fn storage_inside_a_covered_range_is_skipped() {
    // A two's complement sum over the whole block, stored in its last byte:
    // the classic "everything adds to zero".
    let block =
        Block::new("zero sum", Algorithm::Sum(SumSpec::new(1, 8, Complement::Twos, Order::Big)), vec![0x10..0x1A], at(0x19, Order::Big));
    let mut img = Image::new(image());
    let reg = Registry::empty();
    let (p, _) = propose_correction(std::slice::from_ref(&block), &img, Original::default(), &reg);
    History::default().apply(&mut img, p);
    let total = img.data()[0x10..0x1A].iter().fold(0u8, |s, &b| s.wrapping_add(b));
    assert_eq!(total, 0);
    assert_eq!(verify(&[block], img.data(), Original::default(), &reg)[0].status, Status::Verified);
}

#[test]
fn nested_blocks_settle() {
    // An inner CRC whose storage is covered by an outer sum: correcting the
    // inner one changes the outer one's data, so a second pass is needed.
    let inner = Block::new("inner", crc32(), vec![0x10..0x19], at(0x20, Order::Big));
    let outer =
        Block::new("outer", Algorithm::Sum(SumSpec::new(1, 16, Complement::None, Order::Big)), vec![0x00..0x30], at(0x30, Order::Big));
    let blocks = vec![outer, inner];
    let out = correct_output(&blocks, &image(), Original::default(), &Registry::empty());
    assert!(out.failures().is_empty(), "{:?}", out.recheck);
    assert!(Summary::of(&out.recheck).all_ok());
    assert_eq!(&out.bytes[0x20..0x24], &0xCBF4_3926u32.to_be_bytes());
}

#[test]
fn correct_output_leaves_the_input_alone_and_rechecks() {
    let blocks = vec![Block::new("crc", crc32(), vec![0x10..0x19], at(0x20, Order::Little))];
    let input = image();
    let out = correct_output(&blocks, &input, Original::default(), &Registry::empty());
    assert_eq!(input, image());
    assert_ne!(out.bytes, input);
    assert_eq!(out.recheck[0].status, Status::Verified);
    // Same inputs, same bytes (CHK-6).
    assert_eq!(correct_output(&blocks, &input, Original::default(), &Registry::empty()).bytes, out.bytes);
}

#[test]
fn bad_blocks_are_reported_not_guessed() {
    let reg = Registry::empty();
    let past = Block::new("past", sum8(), vec![0x10..0x100], at(0x20, Order::Big));
    let storage_past = Block::new("storage", sum8(), vec![0x10..0x19], at(0x40, Order::Big));
    let words =
        Block::new("words", Algorithm::Sum(SumSpec::new(2, 16, Complement::None, Order::Big)), vec![0x10..0x19], at(0x30, Order::Big));
    let routine = Block::new(
        "ecu",
        Algorithm::Routine { id: "acme.edc".into(), params: serde_json::Value::Null },
        vec![0x10..0x19],
        at(0x30, Order::Big),
    );
    let r = verify(&[past.clone(), storage_past, words, routine.clone()], &image(), Original::default(), &reg);
    assert!(matches!(r[0].status, Status::Failed(_)));
    assert!(matches!(r[1].status, Status::Failed(_)));
    assert!(matches!(r[2].status, Status::Failed(ref m) if m.contains("whole number")));
    assert!(matches!(r[3].status, Status::Unsupported(_)));
    assert_eq!(Summary::of(&r).label(), "4 unknown");
    let (p, refused) = propose_correction(&[past, routine], &Image::new(image()), Original::default(), &reg);
    assert!(p.is_empty());
    assert_eq!(refused.len(), 2);
}

#[test]
fn needs_original_waits_for_stock_evidence() {
    let mut block = Block::new("crc", crc32(), vec![0x10..0x19], at(0x20, Order::Little));
    block.needs_original = true;
    let original = image();
    let reg = Registry::empty();
    let none = verify(std::slice::from_ref(&block), &image(), Original { bytes: Some(&original), evidence: None }, &reg);
    assert!(matches!(none[0].status, Status::MissingPrerequisite(ref m) if m.contains("needs_original")));
    let sha = crate::project::fsio::sha256_hex(&original);
    let marked =
        OriginalEvidence { sha256: sha.clone(), source: EvidenceSource::UserMarked, note: String::new(), recorded_at: String::new() };
    let r = verify(std::slice::from_ref(&block), &image(), Original { bytes: Some(&original), evidence: Some(&marked) }, &reg);
    assert!(matches!(r[0].status, Status::MissingPrerequisite(_)), "marking the original is not stock evidence");
    let other = OriginalEvidence { sha256: "00".into(), source: EvidenceSource::ReadFromEcu, ..marked.clone() };
    let r = verify(std::slice::from_ref(&block), &image(), Original { bytes: Some(&original), evidence: Some(&other) }, &reg);
    assert!(matches!(r[0].status, Status::MissingPrerequisite(ref m) if m.contains("another file")));
    let read = OriginalEvidence { source: EvidenceSource::ReadFromEcu, ..marked };
    let r = verify(&[block], &image(), Original { bytes: Some(&original), evidence: Some(&read) }, &reg);
    assert!(matches!(r[0].status, Status::Invalid { .. }));
}

/// A stand-in ECU routine: XOR of the data, stored as one byte, needing the
/// original. Shows the EXT-4 path, not a real algorithm.
struct Xor;

impl ChecksumRoutine for Xor {
    fn info(&self) -> MethodInfo {
        MethodInfo {
            id: "test.xor".into(),
            version: "1".into(),
            name: "XOR".into(),
            variants: vec!["test".into()],
            covers: "the block".into(),
            storage_bytes: 1,
            needs_original: true,
            qualified: false,
        }
    }

    fn compute(&self, input: &Input) -> Result<Vec<u8>, String> {
        assert!(input.original.is_some(), "the host passes the stock original");
        let data = input.block.data(input.image, None).ok_or("range")?;
        Ok(vec![data.iter().fold(0, |a, b| a ^ b)])
    }
}

#[test]
fn routines_verify_and_correct_like_the_built_in_ones() {
    let mut reg = Registry::empty();
    reg.register(Box::new(Xor));
    assert_eq!(reg.methods()[0].id, "test.xor");
    let block = Block::new(
        "xor",
        Algorithm::Routine { id: "test.xor".into(), params: serde_json::Value::Null },
        vec![0x10..0x19],
        Storage { offset: 0x30, order: Order::Big, with_complement: true },
    );
    let original = image();
    let read = OriginalEvidence {
        sha256: crate::project::fsio::sha256_hex(&original),
        source: EvidenceSource::ReadFromEcu,
        note: String::new(),
        recorded_at: String::new(),
    };
    let orig = Original { bytes: Some(&original), evidence: Some(&read) };
    // The routine's declaration alone makes it need the original.
    assert!(matches!(verify(std::slice::from_ref(&block), &image(), Original::default(), &reg)[0].status, Status::MissingPrerequisite(_)));
    let mut img = Image::new(image());
    let (p, refused) = propose_correction(std::slice::from_ref(&block), &img, orig, &reg);
    assert!(refused.is_empty());
    History::default().apply(&mut img, p);
    let x = b"123456789".iter().fold(0, |a, b| a ^ b);
    assert_eq!(&img.data()[0x30..0x32], &[x, !x], "value and its complement");
    assert_eq!(verify(&[block], img.data(), orig, &reg)[0].status, Status::Verified);
}

#[test]
fn excluded_ranges_cover_every_storage_and_merge() {
    let mut file = ChecksumsFile::new();
    file.blocks.push(Block::new("a", crc32(), vec![0x10..0x19], at(0x20, Order::Little)));
    file.blocks.push(Block::new("b", sum8(), vec![0x10..0x19], at(0x24, Order::Big)));
    file.blocks.push(Block::new(
        "c",
        Algorithm::MULTIPOINT,
        vec![0..0x10],
        Storage { offset: 0x30, order: Order::Little, with_complement: true },
    ));
    let mut eeprom = Block::new("d", sum8(), vec![0..4], at(0x8, Order::Big));
    eeprom.element_id = "eeprom".into();
    file.blocks.push(eeprom);
    let mut missing =
        Block::new("e", Algorithm::Routine { id: "absent".into(), params: serde_json::Value::Null }, vec![0..4], at(0x3C, Order::Big));
    missing.element_id = "flash".into();
    file.blocks.push(missing);
    let reg = Registry::empty();
    let (ranges, unknown) = excluded_ranges(&file, "flash", "flash", &reg);
    assert_eq!(ranges, vec![0x20..0x25, 0x30..0x38]);
    assert_eq!(unknown, vec!["e".to_string()]);
    let (ranges, unknown) = excluded_ranges(&file, "eeprom", "flash", &reg);
    assert_eq!(ranges, vec![0x8..0x9]);
    assert!(unknown.is_empty());

    // A transfer writing 0x1E..0x28 keeps its bytes either side of the storage.
    let p = Proposal {
        label: "transfer".into(),
        patches: vec![Patch { offset: 0x1E, before: vec![0; 10], after: vec![1; 10] }],
        cells: 10,
        clamped: 0,
        merge_key: None,
    };
    let (p, dropped) = strip_excluded(p, &excluded_ranges(&file, "flash", "flash", &reg).0);
    assert_eq!(dropped, 5);
    assert_eq!(p.patches.iter().map(|q| (q.offset, q.after.len())).collect::<Vec<_>>(), vec![(0x1E, 2), (0x25, 3)]);
}

#[test]
fn uncovered_areas_are_listed() {
    let blocks = vec![
        Block::new("a", sum8(), vec![0x10..0x20, 0x18..0x28], at(0, Order::Big)),
        Block::new("b", sum8(), vec![0x30..0x40], at(0, Order::Big)),
    ];
    assert_eq!(uncovered(&blocks, 0x50), vec![0..0x10, 0x28..0x30, 0x40..0x50]);
    assert_eq!(uncovered(&[], 4), vec![0..4]);
}

#[test]
fn multipoint_tables_read_and_correct() {
    // Data 0x00..0x40, two descriptor entries at 0x40, addresses based at 0x80000.
    let mut bytes: Vec<u8> = (0..0x60u32).map(|i| (i * 7) as u8).collect();
    for (i, (s, e)) in [(0x80000u32, 0x8001Fu32), (0x80020, 0x8003F)].into_iter().enumerate() {
        let at = 0x40 + i * 16;
        bytes[at..at + 4].copy_from_slice(&s.to_le_bytes());
        bytes[at + 4..at + 8].copy_from_slice(&e.to_le_bytes());
        bytes[at + 8..at + 16].fill(0);
    }
    let blocks = read_multipoint_table(&bytes, 0x40, 2, 0x80000).unwrap();
    assert_eq!(blocks[0].ranges, vec![Span { start: 0, end: 0x20 }]);
    assert_eq!(blocks[1].storage.offset, 0x58);
    let out = correct_output(&blocks, &bytes, Original::default(), &Registry::empty());
    assert!(Summary::of(&out.recheck).all_ok());
    let words: u32 = bytes[0..0x20].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]]) as u32).sum();
    assert_eq!(&out.bytes[0x48..0x4C], &words.to_le_bytes());
    assert_eq!(&out.bytes[0x4C..0x50], &(!words).to_le_bytes());
    assert!(read_multipoint_table(&bytes, 0x40, 2, 0x90000).is_err());
    assert!(read_multipoint_table(&bytes, 0x58, 2, 0x80000).is_err());
}

/// Two descriptor entries from offset 0, both covering the first eight bytes.
fn two_entry_table() -> Vec<u8> {
    let mut bytes = vec![0; 32];
    for at in [0, 16] {
        bytes[at + 4..at + 8].copy_from_slice(&7u32.to_le_bytes());
    }
    bytes
}

#[test]
fn a_multipoint_count_larger_than_the_file_is_refused() {
    let err = read_multipoint_table(&two_entry_table(), 0, usize::MAX, 0).unwrap_err();
    assert_eq!(err, "entry 2 runs past the end of the file");
}

#[test]
fn a_multipoint_table_at_the_end_of_the_address_range_is_refused() {
    for table in [usize::MAX - 4, usize::MAX] {
        let err = read_multipoint_table(&two_entry_table(), table, 2, 0).unwrap_err();
        assert_eq!(err, "entry 0 runs past the end of the file");
    }
}

#[test]
fn a_multipoint_table_one_entry_past_the_file_is_refused() {
    let err = read_multipoint_table(&two_entry_table(), 0, 3, 0).unwrap_err();
    assert_eq!(err, "entry 2 runs past the end of the file");
}

#[test]
fn a_multipoint_entry_is_read_on_its_own_so_a_refused_one_hides_no_other() {
    let mut bytes = two_entry_table();
    bytes[0..4].copy_from_slice(&9u32.to_le_bytes());
    assert_eq!(read_multipoint_entry(&bytes, 0, 0, 0).unwrap_err(), "entry 0: 9h–7h is not inside the file");
    let second = read_multipoint_entry(&bytes, 0, 1, 0).unwrap();
    assert_eq!((second.name.as_str(), second.storage.offset), ("multipoint 2", 24));
    assert_eq!(read_multipoint_entry(&bytes, 0, 2, 0).unwrap_err(), "entry 2 runs past the end of the file");
    assert_eq!(read_multipoint_entry(&bytes, 0, usize::MAX, 0).unwrap_err(), format!("entry {} runs past the end of the file", usize::MAX));
    assert_eq!(read_multipoint_table(&two_entry_table(), 0, 2, 0).unwrap()[1], second);
}

#[test]
fn the_file_reads_with_defaults_and_round_trips() {
    // Every field but `schemaVersion` has a default; that one is required.
    let empty: ChecksumsFile = serde_json::from_str(r#"{"schemaVersion":1}"#).unwrap();
    assert_eq!(empty, ChecksumsFile::new());
    assert_eq!(empty.schema_version, crate::project::SCHEMA_VERSION);
    assert!(serde_json::from_str::<ChecksumsFile>("{}").is_err(), "no schemaVersion is invalid");
    let mut file = ChecksumsFile::new();
    file.blocks.push(Block::new("crc", crc32(), vec![0x10..0x19], at(0x20, Order::Little)));
    file.blocks.push(Block::new(
        "x",
        Algorithm::Routine { id: "r".into(), params: serde_json::json!({"k": 1}) },
        vec![0..1],
        at(0, Order::Big),
    ));
    let text = serde_json::to_string(&file).unwrap();
    assert!(text.contains("\"kind\":\"crc\"") && text.contains("\"withComplement\":false"));
    assert_eq!(serde_json::from_str::<ChecksumsFile>(&text).unwrap(), file);
    // A block written without the optional fields.
    let b: Block = serde_json::from_str(
        r#"{"id":"1","name":"n","algorithm":{"kind":"sum","word":1,"bits":8},"ranges":[{"start":0,"end":4}],"storage":{"offset":4}}"#,
    )
    .unwrap();
    assert_eq!(b.storage.order, Order::Big);
    assert!(!b.needs_original);
}

#[test]
fn labels() {
    assert_eq!(crc32().label(), "CRC-32/ISO-HDLC");
    assert_eq!(sum8().label(), "8-bit sum of bytes");
    assert_eq!(Algorithm::MULTIPOINT.label(), "32-bit sum of 16-bit LoHi words");
    assert_eq!(Summary::default().label(), "no blocks");
    assert!(MODULE_VERSION.starts_with("lt-core-checksum/"));
}

#[test]
fn a_block_whose_routine_is_marked_unavailable_says_why_and_is_never_a_pass() {
    let mut reg = Registry::empty();
    reg.mark_unavailable("acme.edc", "Acme EDC needs you to sign in: Sign in under Plugins");
    let routine = Block::new(
        "ecu",
        Algorithm::Routine { id: "acme.edc".into(), params: serde_json::Value::Null },
        vec![0x10..0x19],
        at(0x30, Order::Big),
    );
    let other = Block::new(
        "other",
        Algorithm::Routine { id: "unmarked".into(), params: serde_json::Value::Null },
        vec![0x10..0x19],
        at(0x30, Order::Big),
    );
    let r = verify(&[routine.clone(), other.clone()], &image(), Original::default(), &reg);
    assert_eq!(r[0].status, Status::CannotCheck("Acme EDC needs you to sign in: Sign in under Plugins".into()));
    assert_eq!(r[0].status.label(), "cannot be checked: Acme EDC needs you to sign in: Sign in under Plugins");
    assert!(matches!(r[1].status, Status::Unsupported(_)), "an id nobody marked keeps the old wording");
    let s = Summary::of(&r);
    assert!(!s.all_ok(), "never counted as passing");
    assert_eq!(s.unknown, 2);
    let (p, refused) = propose_correction(&[routine], &Image::new(image()), Original::default(), &reg);
    assert!(p.is_empty() && refused.len() == 1, "nothing is written for a block that cannot be checked");
}

#[test]
fn six_nested_checks_correct_in_either_order_and_cycles_leave_no_proposal() {
    let reg = Registry::empty();
    let mut blocks: Vec<_> =
        (0..6).map(|i| Block::new(format!("Link {i}"), sum8(), vec![i..i + 1], at(i as u64 + 1, Order::Big))).collect();
    let image = Image::new(vec![1, 0, 0, 0, 0, 0, 0]);
    for _ in 0..2 {
        let result = correct_output(&blocks, image.data(), Original::default(), &reg);
        assert_eq!(result.bytes, [1; 7]);
        assert!(result.refused.is_empty() && Summary::of(&result.recheck).all_ok());
        let (proposal, refused) = propose_correction(&blocks, &image, Original::default(), &reg);
        assert!(refused.is_empty());
        assert_eq!(proposal.patches[0].after, [1; 6]);
        blocks.reverse();
    }
    blocks[0].ranges.push(Span { start: 6, end: 7 });
    let (proposal, refused) = propose_correction(&blocks, &image, Original::default(), &reg);
    assert!(proposal.is_empty() && refused[0].reason.contains("Circular"));
    let result = correct_output(&blocks, image.data(), Original::default(), &reg);
    assert_eq!(result.bytes, image.data());
    assert_eq!(result.recheck, verify(&blocks, image.data(), Original::default(), &reg));
}

/// What the hex view draws: sorted, merged, cut to the file, whatever the blocks say.
#[test]
fn reach_is_merged_cut_to_the_file_and_leaves_out_unknown_storage() {
    let at = |offset, with_complement| Storage { offset, order: Order::Big, with_complement };
    let blocks = [
        Block::new("a", Algorithm::MULTIPOINT, vec![0x40..0x60, 0x10..0x20], at(0x60, true)),
        Block::new("b", Algorithm::MULTIPOINT, vec![0x1C..0x30, 0xF0..0x200], at(u64::MAX, true)),
        Block::new("c", Algorithm::Routine { id: "gone".into(), params: serde_json::Value::Null }, vec![0x300..0x400], at(0x70, false)),
    ];
    let reach = Reach::of(&blocks, 0x100, &Registry::empty());
    assert_eq!(reach.covered, [0x10..0x30, 0x40..0x60, 0xF0..0x100]);
    assert_eq!(reach.storage, [0x60..0x68]);
    assert!(reach.covers(0x2F..0x31) && !reach.covers(0x30..0x40) && !reach.covers(0xE0..0xF0));
    assert_eq!(reach.storage_at(0x66..0x6A), Some(0x60..0x68));
    assert_eq!(reach.storage_at(0x68..0x6C), None);
    assert!(Reach::of(&[], 0x100, &Registry::empty()).is_empty());
}

#[test]
fn a_block_cannot_cover_more_bytes_than_the_file_holds() {
    let bytes = image();
    let storage = at(0x20, Order::Little);
    let twice = Block::new("twice", crc32(), vec![0..bytes.len(), 0..bytes.len()], storage.clone());
    assert_eq!(twice.data(&bytes, None), None);
    let past = Block::new("past", crc32(), std::iter::once(0..bytes.len() + 1).collect(), storage.clone());
    let whole = Block::new("whole", crc32(), std::iter::once(0..bytes.len()).collect(), storage);
    assert_eq!(whole.data(&bytes, None), Some(bytes.clone()));
    let r = verify(&[twice, past], &bytes, Original::default(), &Registry::empty());
    assert_eq!(r[0].status, Status::Failed("the covered ranges overlap and cover more bytes than the file holds".into()));
    assert_eq!(r[1].status, Status::Failed("a covered range runs past the end of the file".into()));
}
