//! One position of a file read as every type at once, for the data inspector.
//! Each reading looks at no more than [`TEXT_MAX`] bytes, so a view can ask
//! again every frame. Values are the stored numbers: no factor or offset.

use crate::view::Base;

/// The most characters read as text, which is also the widest number.
pub const TEXT_MAX: usize = 8;

/// A number type the bytes can be read as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    U64,
    I64,
    F32,
    F64,
}

impl Kind {
    pub const ALL: [Kind; 10] =
        [Kind::U8, Kind::I8, Kind::U16, Kind::I16, Kind::U32, Kind::I32, Kind::U64, Kind::I64, Kind::F32, Kind::F64];

    /// Bytes read.
    pub fn width(self) -> usize {
        match self {
            Kind::U8 | Kind::I8 => 1,
            Kind::U16 | Kind::I16 => 2,
            Kind::U32 | Kind::I32 | Kind::F32 => 4,
            Kind::U64 | Kind::I64 | Kind::F64 => 8,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::U8 => "Unsigned 8",
            Kind::I8 => "Signed 8",
            Kind::U16 => "Unsigned 16",
            Kind::I16 => "Signed 16",
            Kind::U32 => "Unsigned 32",
            Kind::I32 => "Signed 32",
            Kind::U64 => "Unsigned 64",
            Kind::I64 => "Signed 64",
            Kind::F32 => "Float 32",
            Kind::F64 => "Float 64",
        }
    }
}

/// The value at `at`, written out; `None` if it would run past the end.
///
/// Integers are hex in [`Base::Hex`] and [`Base::Binary`] (64 binary digits
/// could not be read), with a minus sign on a negative one as in the hex view.
/// Floats are always written as numbers: their hex is the unsigned reading.
pub fn number(bytes: &[u8], at: usize, kind: Kind, hilo: bool, base: Base) -> Option<String> {
    let width = kind.width();
    let cell = bytes.get(at..at.checked_add(width)?)?;
    let push = |value: u64, &byte: &u8| (value << 8) | u64::from(byte);
    let raw = if hilo { cell.iter().fold(0, push) } else { cell.iter().rev().fold(0, push) };
    let signed = |value: i64| match base {
        Base::Decimal => value.to_string(),
        _ => format!("{}{:0digits$X}", if value < 0 { "-" } else { "" }, value.unsigned_abs(), digits = width * 2),
    };
    let unsigned = || match base {
        Base::Decimal => raw.to_string(),
        _ => format!("{raw:0digits$X}", digits = width * 2),
    };
    Some(match kind {
        Kind::U8 | Kind::U16 | Kind::U32 | Kind::U64 => unsigned(),
        Kind::I8 => signed(i64::from(raw as u8 as i8)),
        Kind::I16 => signed(i64::from(raw as u16 as i16)),
        Kind::I32 => signed(i64::from(raw as u32 as i32)),
        Kind::I64 => signed(raw as i64),
        Kind::F32 => {
            let value = f32::from_bits(raw as u32);
            float(value, f64::from(value))
        }
        Kind::F64 => {
            let value = f64::from_bits(raw);
            float(value, value)
        }
    })
}

/// The shortest text that reads back as the same float, with an exponent where
/// writing every zero would not fit a panel.
fn float<T: std::fmt::Display + std::fmt::LowerExp>(value: T, size: f64) -> String {
    let size = size.abs();
    if size.is_finite() && size != 0.0 && !(1e-6..1e15).contains(&size) { format!("{value:e}") } else { value.to_string() }
}

/// The byte at `at` as eight binary digits.
pub fn bits(bytes: &[u8], at: usize) -> Option<String> {
    bytes.get(at).map(|byte| format!("{byte:08b}"))
}

/// The printable ASCII starting at `at`, up to [`TEXT_MAX`] characters;
/// `None` if the byte there is not printable or is past the end.
pub fn text(bytes: &[u8], at: usize) -> Option<String> {
    let text: String = bytes.get(at..)?.iter().take(TEXT_MAX).take_while(|b| (0x20..=0x7E).contains(*b)).map(|&b| char::from(b)).collect();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BYTES: [u8; 8] = [0x81, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08];

    fn all(bytes: &[u8], hilo: bool, base: Base) -> Vec<Option<String>> {
        Kind::ALL.iter().map(|&k| number(bytes, 0, k, hilo, base)).collect()
    }

    fn some(texts: &[&str]) -> Vec<Option<String>> {
        texts.iter().map(|t| Some((*t).to_string())).collect()
    }

    #[test]
    fn eight_bytes_read_as_every_type_in_both_orders() {
        let hi = all(&BYTES, true, Base::Decimal);
        assert_eq!(
            hi[..8],
            some(&["129", "-127", "33026", "-32510", "2164392708", "-2130574588", "9295995896645158664", "-9150748177064392952"])
        );
        assert_eq!(hi[8], Some(format!("{:e}", f32::from_bits(0x8102_0304))));
        assert_eq!(hi[9], Some(format!("{:e}", f64::from_bits(0x8102_0304_0506_0708))));
        let lo = all(&BYTES, false, Base::Decimal);
        assert_eq!(lo[..8], some(&["129", "-127", "641", "641", "67306113", "67306113", "578437695752307329", "578437695752307329"]));
        assert_eq!(lo[8], Some(format!("{:e}", f32::from_bits(0x0403_0281))));
        assert_eq!(lo[9], Some(format!("{:e}", f64::from_bits(0x0807_0605_0403_0281))));
    }

    #[test]
    fn hex_is_padded_and_a_negative_number_has_a_minus_as_in_the_hex_view() {
        let got = all(&BYTES, true, Base::Hex);
        assert_eq!(got[..8], some(&["81", "-7F", "8102", "-7EFE", "81020304", "-7EFDFCFC", "8102030405060708", "-7EFDFCFBFAF9F8F8"]));
        // Floats stay numbers, and binary has no room for 64 digits.
        assert_eq!(got[8..], all(&BYTES, true, Base::Decimal)[8..]);
        assert_eq!(all(&BYTES, true, Base::Binary), got);
        assert_eq!(number(&[0x00, 0x0A], 0, Kind::U16, true, Base::Hex).as_deref(), Some("000A"));
    }

    #[test]
    fn the_most_negative_integers() {
        let read = |bytes: &[u8], kind, hilo, base| number(bytes, 0, kind, hilo, base).unwrap();
        let mut min = [0u8; 8];
        min[0] = 0x80;
        assert_eq!(read(&min, Kind::I8, true, Base::Decimal), "-128");
        assert_eq!(read(&min, Kind::I16, true, Base::Decimal), "-32768");
        assert_eq!(read(&min, Kind::I32, true, Base::Decimal), "-2147483648");
        assert_eq!(read(&min, Kind::I64, true, Base::Decimal), "-9223372036854775808");
        assert_eq!(read(&min, Kind::I64, true, Base::Hex), "-8000000000000000");
        min.reverse();
        assert_eq!(read(&min, Kind::I64, false, Base::Decimal), "-9223372036854775808");
    }

    #[test]
    fn nan_infinity_and_ordinary_floats() {
        let f32_of = |v: f32| number(&v.to_be_bytes(), 0, Kind::F32, true, Base::Decimal).unwrap();
        let f64_of = |v: f64| number(&v.to_le_bytes(), 0, Kind::F64, false, Base::Decimal).unwrap();
        assert_eq!(f32_of(f32::NAN), "NaN");
        assert_eq!(f32_of(f32::INFINITY), "inf");
        assert_eq!(f32_of(f32::NEG_INFINITY), "-inf");
        assert_eq!(f64_of(f64::NAN), "NaN");
        assert_eq!(f64_of(f64::NEG_INFINITY), "-inf");
        // A float is written at its own precision, not as the nearest double.
        assert_eq!(f32_of(0.1), "0.1");
        assert_eq!(f32_of(0.0), "0");
        assert_eq!(f32_of(-1.5), "-1.5");
        assert_eq!(f32_of(f32::MAX), "3.4028235e38");
        assert_eq!(f64_of(1e-9), "1e-9");
    }

    #[test]
    fn a_value_running_past_the_end_is_not_read() {
        for kind in Kind::ALL {
            let width = kind.width();
            for hilo in [true, false] {
                assert!(number(&BYTES, 8 - width, kind, hilo, Base::Hex).is_some(), "{kind:?} ends at the end");
                assert_eq!(number(&BYTES, 8 - width + 1, kind, hilo, Base::Hex), None, "{kind:?}");
            }
            assert_eq!(number(&BYTES, usize::MAX, kind, true, Base::Hex), None);
            assert_eq!(number(&[], 0, kind, true, Base::Hex), None);
        }
        assert_eq!(bits(&BYTES, 0).as_deref(), Some("10000001"));
        assert_eq!(bits(&BYTES, 1).as_deref(), Some("00000010"));
        assert_eq!(bits(&BYTES, 8), None);
        assert_eq!(text(&BYTES, 8), None);
        assert_eq!(text(&BYTES, usize::MAX), None);
    }

    #[test]
    fn text_stops_at_a_byte_that_does_not_print_and_at_the_limit() {
        assert_eq!(text(b"AB C\0DE", 0).as_deref(), Some("AB C"));
        assert_eq!(text(b"0261S04567", 0).as_deref(), Some("0261S045"));
        assert_eq!(text(b"end", 1).as_deref(), Some("nd"));
        assert_eq!(text(b" ~\x7f", 0).as_deref(), Some(" ~"));
        assert_eq!(text(b"\x1fA", 0), None);
        assert_eq!(text(b"\x80A", 0), None);
    }
}
