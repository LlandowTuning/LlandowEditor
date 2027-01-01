use super::*;
use crate::maps::Origin;
use crate::valuetable::{ValueEntry, ValueTable};

fn pack() -> Pack {
    Pack::new("P", Origin::User)
}

#[test]
fn obd_codes_go_both_ways_for_every_letter_and_the_edges() {
    for (raw, text) in [
        (0x0000u16, "P0000"),
        (0x0123, "P0123"),
        (0x0401, "P0401"),
        (0x1234, "P1234"),
        (0x3FFF, "P3FFF"),
        (0x4100, "C0100"),
        (0x5123, "C1123"),
        (0x8123, "B0123"),
        (0xA456, "B2456"),
        (0xC100, "U0100"),
        (0xD123, "U1123"),
        (0xFFFF, "U3FFF"),
        (0x0A12, "P0A12"),
    ] {
        assert_eq!(obd_text(raw), text, "{raw:#06x}");
        assert_eq!(parse_obd(text), Some(raw), "{text}");
    }
    for raw in (0..=u16::MAX).step_by(7).chain([u16::MAX]) {
        assert_eq!(parse_obd(&obd_text(raw)), Some(raw));
    }
    assert_eq!(parse_obd("p0401"), Some(0x0401));
    assert_eq!(parse_obd(" u0100 "), Some(0xC100));
    assert_eq!(parse_obd("p0a12"), Some(0x0A12));
    for bad in ["", "P040", "P04011", "X0401", "P4401", "P04G1", "0401", "P-401", "PP401"] {
        assert_eq!(parse_obd(bad), None, "{bad:?}");
    }
}

fn img(n: usize) -> Image {
    Image::new(vec![0; n])
}

/// Bosch DFES: parallel tables, each its own address; 5 faults.
fn dfes() -> (FaultTable, Image) {
    let mut b = vec![0u8; 0x100];
    let codes = [0x0401u16, 0xC100, 0x0123, 0, 0x2002];
    for (i, c) in codes.iter().enumerate() {
        b[0x10 + i * 2..0x12 + i * 2].copy_from_slice(&c.to_be_bytes());
        b[0x20 + i * 2..0x22 + i * 2].copy_from_slice(&(0x8000u16 + i as u16).to_be_bytes());
        b[0x30 + i * 2..0x32 + i * 2].copy_from_slice(&0xFFFFu16.to_be_bytes());
        b[0x40 + i * 2..0x42 + i * 2].copy_from_slice(&0x0003u16.to_be_bytes());
        b[0x50 + i] = [3, 5, 24, 0, 7][i];
    }
    let mut t = FaultTable::new(
        "dfes",
        "DFES",
        "flash",
        5,
        vec![
            FaultColumn { code_format: Some(CodeFormat::Obd), ..FaultColumn::new("DTCO", FaultRole::Code, 0x10, DataMode::U16HiLo) },
            FaultColumn {
                code_format: Some(CodeFormat::Raw),
                ..FaultColumn::new("DTCX", FaultRole::CustomerCode, 0x20, DataMode::U16HiLo)
            },
            FaultColumn::new("CtlMsk", FaultRole::Mask, 0x30, DataMode::U16HiLo),
            FaultColumn::new("DisblMsk", FaultRole::Mask, 0x40, DataMode::U16HiLo),
            FaultColumn::new("Cls", FaultRole::Class, 0x50, DataMode::U8),
        ],
    );
    t.count = 5;
    (t, Image::new(b))
}

#[test]
fn bosch_dfes_parallel_tables_read_as_rows() {
    let (t, image) = dfes();
    assert!(t.validate().is_ok() && t.validate_in(0x100).is_ok());
    assert!(t.validate_in(0x54).is_err(), "Cls ends at 0x55");
    let rows = t.read_rows(&pack(), &image, 0..5);
    let text = |r: usize| rows[r].iter().map(|c| c.as_ref().unwrap().text.clone()).collect::<Vec<_>>();
    assert_eq!(text(0), ["P0401", "0x8000", "0xFFFF", "0x0003", "3"]);
    assert_eq!(text(1), ["U0100", "0x8001", "0xFFFF", "0x0003", "5"]);
    assert_eq!(text(3)[0], "P0000");
    assert_eq!(text(4)[4], "7");
    assert_eq!(t.grid_columns().len(), 5);
}

/// EDC16: four codes per fault path, then class.
fn edc16() -> (FaultTable, Image) {
    let mut b = vec![0u8; 0x80];
    // path 0: codes at 0x10..0x18, path 1 at 0x18..0x20, path 2 at 0x20..0x28
    let path = [[0x0087u16, 0, 0x0088, 0], [0x0401, 0x0402, 0, 0], [0xC100, 0, 0, 0]];
    for (p, codes) in path.iter().enumerate() {
        for (j, c) in codes.iter().enumerate() {
            let at = 0x10 + p * 8 + j * 2;
            b[at..at + 2].copy_from_slice(&c.to_le_bytes());
        }
    }
    b[0x40..0x43].copy_from_slice(&[1, 2, 3]);
    let t = FaultTable::new(
        "dsm",
        "DSM",
        "flash",
        3,
        vec![
            FaultColumn {
                per_fault: 4,
                code_format: Some(CodeFormat::Obd),
                ..FaultColumn::new("CDC", FaultRole::Code, 0x10, DataMode::U16LoHi)
            },
            FaultColumn::new("Cla", FaultRole::Class, 0x40, DataMode::U8),
        ],
    );
    (t, Image::new(b))
}

#[test]
fn edc16_four_codes_per_path_make_four_grid_columns() {
    let (t, image) = edc16();
    assert!(t.validate().is_ok() && t.validate_in(0x80).is_ok());
    let g = t.grid_columns();
    assert_eq!(g.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["CDC 1", "CDC 2", "CDC 3", "CDC 4", "Cla"]);
    let rows = t.read_rows(&pack(), &image, 0..3);
    let text = |r: usize| rows[r].iter().map(|c| c.as_ref().unwrap().text.clone()).collect::<Vec<_>>();
    assert_eq!(text(0), ["P0087", "P0000", "P0088", "P0000", "1"]);
    assert_eq!(text(1), ["P0401", "P0402", "P0000", "P0000", "2"]);
    assert_eq!(text(2)[0], "U0100");
    assert_eq!(t.columns[0].stride_bytes(), 8, "four codes of two bytes");
    assert_eq!(t.columns[0].entry_offset(2, 1), Some(0x22));
    // Found in any of the four.
    let hits = t.find_code(&pack(), &image, "P0402");
    assert_eq!(hits, [Hit { row: 1, column: 0, entry: 1 }]);
}

/// Delphi: 16-byte records, the code twice, with enable fields.
fn delphi() -> (FaultTable, Image) {
    let mut b = vec![0u8; 0x100];
    for (i, code) in [0x2453u16, 0x0300].iter().enumerate() {
        let at = 0x20 + i * 16;
        b[at..at + 2].copy_from_slice(&code.to_be_bytes());
        b[at + 2..at + 4].copy_from_slice(&code.to_be_bytes());
        b[at + 4] = 1;
        b[at + 5] = 0x40;
        b[at + 6..at + 8].copy_from_slice(&0x00FFu16.to_be_bytes());
    }
    let t = FaultTable::new(
        "rec",
        "Records",
        "flash",
        2,
        vec![
            FaultColumn {
                stride: Some(16),
                code_format: Some(CodeFormat::Obd),
                ..FaultColumn::new("Code", FaultRole::Code, 0x20, DataMode::U16HiLo)
            },
            FaultColumn {
                stride: Some(16),
                code_format: Some(CodeFormat::Raw),
                ..FaultColumn::new("Copy", FaultRole::CustomerCode, 0x22, DataMode::U16HiLo)
            },
            FaultColumn { stride: Some(16), ..FaultColumn::new("Enable", FaultRole::Enable, 0x24, DataMode::U8) },
            FaultColumn {
                stride: Some(16),
                bits: Some(BitField { offset: 6, width: 2 }),
                ..FaultColumn::new("Mode", FaultRole::Other, 0x25, DataMode::U8)
            },
            FaultColumn { stride: Some(16), ..FaultColumn::new("Mask", FaultRole::Mask, 0x26, DataMode::U16HiLo) },
        ],
    );
    (t, Image::new(b))
}

#[test]
fn delphi_records_share_a_stride_and_differ_in_address() {
    let (t, image) = delphi();
    assert!(t.validate().is_ok());
    let rows = t.read_rows(&pack(), &image, 0..2);
    let text = |r: usize| rows[r].iter().map(|c| c.as_ref().unwrap().text.clone()).collect::<Vec<_>>();
    assert_eq!(text(0), ["P2453", "0x2453", "1", "1", "0x00FF"], "bits 6-7 of 0x40 are 1");
    assert_eq!(text(1)[0], "P0300");
    assert_eq!(t.columns[0].span(2), Some(0x20..0x32));
    // The last record's last column ends inside the file; one byte short would not.
    assert!(t.validate_in(0x38).is_ok() && t.validate_in(0x37).is_err());
}

#[test]
fn a_table_is_checked_for_its_columns_and_where_they_lie() {
    let (good, _) = dfes();
    let bad = |f: &dyn Fn(&mut FaultTable)| {
        let mut t = good.clone();
        f(&mut t);
        t.validate().unwrap_err()
    };
    assert!(bad(&|t| t.id = "a b".into()).contains("fault table ID"));
    assert!(bad(&|t| t.name = " ".into()).contains("needs a name"));
    assert!(bad(&|t| t.count = 0).contains("1 to"));
    assert!(bad(&|t| t.count = MAX_FAULTS + 1).contains("1 to"));
    assert!(bad(&|t| t.columns.clear()).contains("columns"));
    assert!(bad(&|t| t.columns[0].name = "".into()).contains("needs a name"));
    assert!(bad(&|t| t.columns[0].storage = DataMode::F32HiLo).contains("whole numbers"));
    assert!(bad(&|t| t.columns[0].per_fault = 0).contains("perFault"));
    assert!(bad(&|t| t.columns[0].per_fault = 17).contains("perFault"));
    assert!(bad(&|t| t.columns[0].stride = Some(0)).contains("stride"));
    assert!(bad(&|t| t.columns[2].code_format = Some(CodeFormat::Raw)).contains("only for code"));
    assert!(bad(&|t| t.columns[0].storage = DataMode::U8).contains("16-bit"));
    assert!(bad(&|t| t.columns[0].bits = Some(BitField { offset: 0, width: 4 })).contains("16-bit"));
    assert!(bad(&|t| t.columns[4].bits = Some(BitField { offset: 6, width: 4 })).contains("do not fit"));
    assert!(bad(&|t| t.columns[4].value_table = Some("x y".into())).contains("value table ID"));
    // Overlapping columns are allowed.
    let mut t = good.clone();
    t.columns[1].address = t.columns[0].address;
    assert!(t.validate().is_ok());
    // Past the end for the last fault only.
    let mut t = good;
    t.count = 5;
    t.columns[4].address = 0xFC;
    assert!(t.validate_in(0x100).is_err());
    t.columns[4].address = u64::MAX - 1;
    assert!(t.validate_in(usize::MAX).is_err());
}

#[test]
fn a_value_table_names_the_numbers_and_decimal_is_the_fallback() {
    let mut p = pack();
    let mut vt = ValueTable::new("cls", "Classes");
    vt.entries = vec![ValueEntry::new(3, None, "Emission")];
    p.value_tables.push(vt);
    let (mut t, image) = dfes();
    t.columns[4].value_table = Some("cls".into());
    assert_eq!(t.cell(&p, &image, 4, 0, 0).unwrap().text, "Emission");
    assert_eq!(t.cell(&p, &image, 4, 1, 0).unwrap().text, "5");
    assert_eq!(t.columns[4].parse(&p, "emission"), Ok(3));
    assert_eq!(t.columns[4].parse(&p, "9"), Ok(9));
    assert!(t.cell(&p, &image, 4, 9, 0).is_none() && t.cell(&p, &image, 9, 0, 0).is_none() && t.cell(&p, &image, 4, 0, 1).is_none());
}

#[test]
fn find_by_code_in_every_spelling() {
    let (t, image) = dfes();
    let find = |q: &str| t.find_code(&pack(), &image, q).iter().map(|h| (h.row, h.column)).collect::<Vec<_>>();
    assert_eq!(find("P0401"), [(0, 0)]);
    assert_eq!(find("p0401"), [(0, 0)]);
    assert_eq!(find("0401"), [(0, 0)], "as part of the shown code");
    assert_eq!(find("0x0401"), [(0, 0)], "as hex");
    assert_eq!(find("$0401"), [(0, 0)]);
    assert_eq!(find("U0100"), [(1, 0)]);
    assert_eq!(find("0xC100"), [(1, 0)]);
    assert_eq!(find("P0"), [(0, 0), (2, 0), (3, 0)], "part of the code");
    assert_eq!(find("0x8002"), [(2, 1)], "the customer code column is searched too (hex)");
    assert!(find("P9999").is_empty() && find("").is_empty() && find("zz").is_empty());
    assert!(find("0x0003").is_empty(), "mask columns are not searched");
}

#[test]
fn a_cell_edit_is_a_proposal_that_writes_nothing_itself() {
    let (t, image) = dfes();
    let p = t.propose_cell(&pack(), &image, 0, 0, 0, "P0402").unwrap();
    assert_eq!((p.cells, p.patches.len()), (1, 1));
    assert_eq!((p.patches[0].offset, p.patches[0].before.clone(), p.patches[0].after.clone()), (0x10, vec![0x04, 0x01], vec![0x04, 0x02]));
    assert_eq!(image.data()[0x11], 0x01, "the image is untouched");
    assert!(t.propose_cell(&pack(), &image, 0, 0, 0, "P0401").unwrap().is_empty(), "no change, no step");
    assert_eq!(t.propose_cell(&pack(), &image, 4, 1, 0, "0x10").unwrap().patches[0].after, vec![16]);
    assert!(t.propose_cell(&pack(), &image, 4, 1, 0, "300").unwrap_err().contains("outside"));
    assert!(t.propose_cell(&pack(), &image, 4, 1, 0, "abc").is_err());
    assert!(t.propose_cell(&pack(), &image, 9, 0, 0, "1").is_err() && t.propose_cell(&pack(), &image, 0, 9, 0, "1").is_err());
    // A bit field keeps the other bits.
    let (d, img) = delphi();
    let p = d.propose_cell(&pack(), &img, 3, 0, 0, "2").unwrap();
    assert_eq!(p.patches[0].after, vec![0x80]);
}

#[test]
fn switch_off_sets_enable_and_class_to_zero_and_lists_each_cell() {
    let (t, image) = dfes();
    let s = t.switch_off(&pack(), &image, &[1, 3]).unwrap();
    assert_eq!(s.changes.len(), 1, "fault 3's class is already 0");
    assert_eq!(
        (s.changes[0].row, s.changes[0].column_name.as_str(), s.changes[0].old.as_str(), s.changes[0].new.as_str()),
        (1, "Cls", "5", "0")
    );
    assert_eq!(s.proposal.cells, 1);
    assert_eq!(s.proposal.patches[0].offset, 0x51);
    // Codes and masks are never touched.
    let all = t.switch_off(&pack(), &image, &[0, 1, 2, 3, 4]).unwrap();
    assert!(all.proposal.patches.iter().all(|p| p.offset >= 0x50));
    assert_eq!(all.changes.len(), 4);
    // Enable and class columns together, with perFault and bits.
    let (d, img) = delphi();
    let s = d.switch_off(&pack(), &img, &[0]).unwrap();
    assert_eq!(s.changes.iter().map(|c| c.column_name.as_str()).collect::<Vec<_>>(), ["Enable"]);
    let (mut e, img) = edc16();
    e.columns.push(FaultColumn { per_fault: 2, ..FaultColumn::new("En", FaultRole::Enable, 0x50, DataMode::U8) });
    let mut b = img.data().to_vec();
    b[0x50..0x56].copy_from_slice(&[1, 1, 1, 0, 1, 1]);
    let img = Image::new(b);
    let s = e.switch_off(&pack(), &img, &[0, 2]).unwrap();
    assert_eq!(s.changes.len(), 2 + 2 + 2, "class of faults 0 and 2, and both enable entries of each (stride 2)");
    // No suitable column: a clear refusal.
    let mut none = t.clone();
    none.columns.truncate(4);
    let e = none.switch_off(&pack(), &image, &[0]).unwrap_err();
    assert!(e.contains("no enable or class column"), "{e}");
    assert!(t.switch_off(&pack(), &image, &[99]).is_err());
    // Nothing to change is not an error.
    let (mut z, _) = dfes();
    z.columns.truncate(5);
    let s = z.switch_off(&pack(), &img_zero(), &[0]).unwrap();
    assert!(s.changes.is_empty() && s.proposal.is_empty());
}

#[test]
fn switch_off_clears_enable_and_class_that_share_a_word() {
    let column = |name, role, offset, width| FaultColumn {
        bits: Some(BitField { offset, width }),
        ..FaultColumn::new(name, role, 0x10, DataMode::U8)
    };
    let mut t = FaultTable::new(
        "s",
        "Shared",
        "flash",
        2,
        vec![column("Enable", FaultRole::Enable, 0, 2), column("Class", FaultRole::Class, 4, 4)],
    );
    t.count = 2;
    let mut b = vec![0u8; 0x20];
    b[0x10..0x12].copy_from_slice(&[0xAD, 0x5E]);
    let mut image = Image::new(b.clone());
    let s = t.switch_off(&pack(), &image, &[0]).unwrap();
    assert_eq!((s.changes.len(), s.proposal.cells, s.proposal.patches.len()), (2, 2, 1));
    let mut history = crate::edit::History::default();
    history.apply(&mut image, s.proposal);
    assert_eq!(&image.data()[0x10..0x12], &[0x0C, 0x5E], "bits 2 and 3 and the other fault stay");
    history.undo(&mut image);
    assert_eq!(image.data(), &b[..], "one undo step");
}

fn img_zero() -> Image {
    img(0x100)
}

#[test]
fn a_table_moves_with_its_data_or_goes_when_a_column_would_be_cut() {
    let (t, _) = dfes();
    let front = |a: u64, b: u64| (a >= 0x20).then(|| a - 0x20..b - 0x20);
    assert!(t.moved(front).is_none(), "DTCO starts at 0x10: cut");
    let shift = |a: u64, b: u64| Some(a + 16..b + 16);
    let m = t.moved(shift).unwrap();
    assert_eq!(m.columns[0].address, 0x20);
    assert_eq!(m.columns[4].address, 0x60);
    assert_eq!(m.columns[4].per_fault, 1);
}

#[test]
fn serde_matches_the_spec() {
    let spec = r#"{ "id": "dfes", "name": "Fault codes", "count": 1638,
          "columns": [
            { "name": "OBD code", "role": "code", "address": 2749104, "storage": "u16HiLo", "codeFormat": "obd" },
            { "name": "Class", "role": "class", "address": 2641786, "storage": "u8" },
            { "name": "Disable mask", "role": "mask", "address": 2704032, "storage": "u16HiLo", "signed": false, "bits": null, "stride": 2, "perFault": 1, "valueTable": null, "x": 1 }
          ] }"#;
    let t: FaultTable = serde_json::from_str(spec).unwrap();
    assert_eq!((t.count, t.columns.len(), t.columns[0].code_format, t.columns[2].stride), (1638, 3, Some(CodeFormat::Obd), Some(2)));
    let again = serde_json::to_value(&t).unwrap();
    assert!(again["columns"][1].get("perFault").is_none(), "the default is not written");
    assert!(again.get("elementId").is_none());
    assert_eq!(serde_json::from_value::<FaultTable>(again).unwrap(), t);
    let four = serde_json::to_value(FaultColumn { per_fault: 4, ..FaultColumn::new("c", FaultRole::Code, 0, DataMode::U16HiLo) }).unwrap();
    assert_eq!(four["perFault"], 4);
}

#[test]
fn two_thousand_faults_by_eight_columns_read_in_one_pass() {
    let count = 2000u32;
    let mut bytes = vec![0u8; 8 * 2 * count as usize + 64];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = (i % 251) as u8;
    }
    let cols: Vec<FaultColumn> = (0..8)
        .map(|c| FaultColumn {
            code_format: (c == 0).then_some(CodeFormat::Obd),
            ..FaultColumn::new(
                &format!("c{c}"),
                if c == 0 { FaultRole::Code } else { FaultRole::Other },
                32 + c as u64 * 2 * u64::from(count),
                DataMode::U16HiLo,
            )
        })
        .collect();
    let t = FaultTable::new("big", "Big", "flash", count, cols);
    let image = Image::new(bytes);
    assert!(t.validate().is_ok() && t.validate_in(image.len()).is_ok());
    let start = std::time::Instant::now();
    let rows = t.read_rows(&pack(), &image, 0..count);
    let hits = t.find_code(&pack(), &image, "P0");
    assert_eq!(rows.len(), 2000);
    assert!(rows.iter().all(|r| r.len() == 8 && r.iter().all(Option::is_some)));
    assert!(!hits.is_empty());
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}
