//! Every data mode: a cell's number to bytes and back, and bytes to number and back.

use le_core::edit::raw_for_number;
use le_core::{DataMode, Image, decode};

use crate::cases;

pub const MODES: [DataMode; 7] =
    [DataMode::U8, DataMode::U16HiLo, DataMode::U16LoHi, DataMode::U32HiLo, DataMode::U32LoHi, DataMode::F32HiLo, DataMode::F32LoHi];

/// The bits a cell of the mode holds.
pub fn mask(mode: DataMode) -> u32 {
    u32::MAX >> (32 - mode.width() * 8)
}

/// Raw cell to bytes and back, and the number it stands for back to the raw cell.
///
/// Exceptions, all by design: a float that is NaN is never written from a number
/// (0, reported as clamped), and an infinity is held at the largest finite float.
/// The signed flag means nothing to a float.
fn raw_round_trips(mode: DataMode, raw: u32) {
    let mut cell = [0u8; 4];
    mode.encode(raw, &mut cell[..mode.width()]);
    assert_eq!(decode(&cell, 0, mode), Some(raw), "{mode:?} {raw:#X}");
    for signed in [false, true] {
        assert_eq!(mode.from_order_key(mode.order_key(raw, signed), signed), raw, "{mode:?} {raw:#X} order key");
        let number = mode.number(raw, signed);
        let back = raw_for_number(mode, signed, number);
        let want = if !mode.is_float() || number.is_finite() {
            (raw, false)
        } else if number.is_nan() {
            (0, true)
        } else {
            (f32::MAX.copysign(number as f32).to_bits(), true)
        };
        assert_eq!(back, want, "{mode:?} signed {signed} {raw:#X} is {number}");
    }
}

#[test]
fn every_raw_value_goes_to_bytes_and_back() {
    for mode in MODES {
        if mode.width() <= 2 {
            (0..=mask(mode)).for_each(|raw| raw_round_trips(mode, raw));
        } else {
            for raw in [0, 1, 0x7FFF_FFFF, 0x8000_0000, 0x8000_0001, u32::MAX, f32::INFINITY.to_bits(), f32::MAX.to_bits()] {
                raw_round_trips(mode, raw);
            }
            cases(0x1001, 4000, |rng| raw_round_trips(mode, rng.u32()));
        }
    }
}

/// Bytes read as a cell and written back are the same bytes, at any offset and
/// in every mode: a float keeps its bits, NaN payloads included.
#[test]
fn random_bytes_decode_and_encode_back() {
    cases(0x1002, 3000, |rng| {
        let mode = rng.pick(&MODES);
        let bytes = rng.bytes(16);
        let at = rng.below(bytes.len() - mode.width() + 1);
        let raw = decode(&bytes, at, mode).unwrap();
        assert_eq!(raw & !mask(mode), 0);
        let mut cell = vec![0; mode.width()];
        mode.encode(raw, &mut cell);
        assert_eq!(cell, bytes[at..at + mode.width()], "{mode:?} at {at}");

        // The same through an image: only the cell's own bytes change.
        let mut image = Image::new(vec![0; 16]);
        assert!(image.write(at, &cell));
        assert_eq!(image.read(at, mode), Some(raw));
        assert!(image.data().iter().enumerate().all(|(i, &b)| b == 0 || (at..at + mode.width()).contains(&i)));
    });
}
