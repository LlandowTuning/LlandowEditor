//! A fault table definition (JSON) and an image, both arbitrary bytes: reading
//! the table, finding a code, editing a cell, "switch off", and the symbol
//! conversions never panic and never allocate by the table's own size (SPEC3 SEC-6).
#![no_main]

use le_core::Image;
use le_core::faults;
use le_core::maps::{Origin, Pack};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // The first byte says where the definition ends and the image begins.
    let Some((&cut, rest)) = data.split_first() else { return };
    let cut = (cut as usize * rest.len() / 256).min(rest.len());
    let (definition, bytes) = rest.split_at(cut);
    let image = Image::new(bytes.to_vec());
    let mut pack = Pack::new("fuzz", Origin::User);

    // A float map written to with numbers taken from the bytes (including NaN and
    // infinities): no float cell ever takes a value that is not a finite number.
    if bytes.len() >= 16 {
        let value = f64::from_bits(u64::from_le_bytes(bytes[..8].try_into().unwrap()));
        for storage in [le_core::DataMode::F32HiLo, le_core::DataMode::F32LoHi] {
            let mut map = le_core::maps::MapDef::new("f", "e", 8, 1, 1, storage);
            map.factor = 1.0;
            if let Ok(p) = map.propose_values(&image, &[(8, value)], "fuzz") {
                for patch in &p.patches {
                    let cell: [u8; 4] = patch.after[..4].try_into().unwrap();
                    let raw = if storage == le_core::DataMode::F32HiLo { u32::from_be_bytes(cell) } else { u32::from_le_bytes(cell) };
                    assert!(f32::from_bits(raw).is_finite());
                }
            }
        }
    }

    if let Ok(table) = faults::table_from_json(definition) {
        let valid = table.validate().is_ok() && table.validate_in(image.len()).is_ok();
        // Whatever the table says, asking for a cell is safe.
        let _ = table.cell(&pack, &image, 0, 0, 0);
        let _ = table.grid_columns();
        if valid {
            let rows = table.count.min(32);
            let _ = table.read_rows(&pack, &image, 0..rows);
            if (table.count as usize) * table.columns.len() <= 20_000 {
                let _ = table.find_code(&pack, &image, "P0401");
                let _ = table.find_code(&pack, &image, "0x0401");
                let _ = table.find_code(&pack, &image, "zz");
            }
            let _ = table.switch_off(&pack, &image, &[0, table.count - 1]);
            let _ = table.propose_cell(&pack, &image, 0, 0, 0, "P0123");
            let _ = table.propose_cell(&pack, &image, 0, 0, 0, "-5");
        }
        pack.fault_tables.push(table);
        let _ = pack.validate();
        let _ = pack.validate_placement(|_| Some(image.len()));
    }
    if let Ok(symbol) = le_core::symbols::symbol_from_json(definition) {
        let _ = symbol.validate();
        let _ = symbol.validate_in(image.len());
        let _ = pack.symbol_value(&symbol, &image);
        let id = symbol.id.clone();
        pack.symbols.push(symbol);
        let _ = pack.propose_symbol_value(&id, &image, "1.5");
        let _ = pack.find_symbols("a");
        let _ = pack.validate();
    }
    if let Ok(text) = std::str::from_utf8(definition) {
        let _ = faults::parse_obd(text);
    }
    for raw in data.chunks(2).take(64) {
        let v = raw.iter().fold(0u16, |a, b| a << 8 | *b as u16);
        assert_eq!(faults::parse_obd(&faults::obd_text(v)), Some(v));
    }
});
