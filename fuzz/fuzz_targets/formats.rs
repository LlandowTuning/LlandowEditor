//! Intel HEX and Motorola S-record readers: any input is read or refused,
//! never a panic, and an image never exceeds the size limit (SPEC3 SEC-6).
#![no_main]

use le_core::formats::{self, FileFormat, ReadOptions};
use libfuzzer_sys::fuzz_target;

const LIMIT: usize = 1 << 20;

fuzz_target!(|data: &[u8]| {
    let opts = ReadOptions { fill: 0xFF, max_len: LIMIT };
    let _ = formats::detect(data);
    for result in [
        formats::read(data, &opts),
        formats::read_as(FileFormat::IntelHex, data, &opts),
        formats::read_as(FileFormat::SRecord, data, &opts),
    ] {
        if let Ok(image) = result {
            assert!(image.bytes.len() <= LIMIT, "an image larger than the limit was allocated");
        }
    }
});
