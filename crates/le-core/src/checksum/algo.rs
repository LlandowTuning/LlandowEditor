//! The generic algorithms: additive sums and parameterised CRCs.
//!
//! Both are pure functions of a byte string. The CRC follows the Rocksoft
//! model used by the CRC catalogue (Greg Cook's "Catalogue of parametrised CRC
//! algorithms"): width, poly, init, refin, refout, xorout. Each named preset
//! below is checked against the catalogue's `check` value, the CRC of the ASCII
//! string `123456789`.

use serde::{Deserialize, Serialize};

/// Byte order of a word, in the data or in the stored checksum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Order {
    /// High byte first (Motorola, "HiLo").
    #[default]
    Big,
    /// Low byte first (Intel, "LoHi").
    Little,
}

impl Order {
    pub fn label(self) -> &'static str {
        match self {
            Order::Big => "HiLo",
            Order::Little => "LoHi",
        }
    }

    /// Read `bytes` (1, 2 or 4 of them) as an unsigned number.
    pub fn read(self, bytes: &[u8]) -> u32 {
        let mut v = 0u32;
        match self {
            Order::Big => bytes.iter().for_each(|&b| v = (v << 8) | b as u32),
            Order::Little => bytes.iter().rev().for_each(|&b| v = (v << 8) | b as u32),
        }
        v
    }

    /// Write the low `width` bytes of `value`.
    pub fn write(self, value: u32, width: usize) -> Vec<u8> {
        let be = value.to_be_bytes();
        let mut out = be[4 - width..].to_vec();
        if self == Order::Little {
            out.reverse();
        }
        out
    }
}

/// What is done to a sum before it is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Complement {
    /// The sum itself.
    #[default]
    None,
    /// Every bit inverted (`!sum`).
    Ones,
    /// The negative (`-sum`), so data plus checksum add up to zero.
    Twos,
}

/// An additive checksum: the data read as words and added up, kept to `bits`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SumSpec {
    /// Bytes per addend: 1, 2 or 4.
    pub word: u8,
    /// Width of the result in bits: 8, 16 or 32.
    pub bits: u8,
    #[serde(default)]
    pub complement: Complement,
    /// Byte order of the addends. Not used for 1-byte words.
    #[serde(default)]
    pub order: Order,
}

impl SumSpec {
    pub const fn new(word: u8, bits: u8, complement: Complement, order: Order) -> Self {
        Self { word, bits, complement, order }
    }

    pub fn validate(&self) -> Result<(), String> {
        if ![1, 2, 4].contains(&self.word) {
            return Err(format!("a sum adds 1, 2 or 4-byte words, not {}", self.word));
        }
        if ![8, 16, 32].contains(&self.bits) {
            return Err(format!("a sum is 8, 16 or 32 bits wide, not {}", self.bits));
        }
        Ok(())
    }

    fn mask(&self) -> u32 {
        if self.bits >= 32 { u32::MAX } else { (1u32 << self.bits) - 1 }
    }

    /// The value to store. The data length must be a whole number of words.
    pub fn compute(&self, data: &[u8]) -> Result<u32, String> {
        self.validate()?;
        let w = self.word as usize;
        if !data.len().is_multiple_of(w) {
            return Err(format!("{} bytes is not a whole number of {w}-byte words", data.len()));
        }
        let sum = match w {
            1 => data.iter().fold(0u32, |s, &b| s.wrapping_add(b as u32)),
            _ => data.chunks_exact(w).fold(0u32, |s, c| s.wrapping_add(self.order.read(c))),
        };
        let mask = self.mask();
        Ok(match self.complement {
            Complement::None => sum & mask,
            Complement::Ones => !sum & mask,
            Complement::Twos => sum.wrapping_neg() & mask,
        })
    }
}

/// A CRC in the catalogue's terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrcSpec {
    /// 8 to 32.
    pub width: u8,
    /// Normal (not reflected) form, without the top bit.
    pub poly: u32,
    pub init: u32,
    pub refin: bool,
    pub refout: bool,
    pub xorout: u32,
}

/// Named CRCs from the catalogue, with its check value for `123456789`.
pub const CRC_PRESETS: &[(&str, CrcSpec, u32)] = &[
    ("CRC-16/ARC", CrcSpec { width: 16, poly: 0x8005, init: 0, refin: true, refout: true, xorout: 0 }, 0xBB3D),
    ("CRC-16/IBM-3740 (CCITT-FALSE)", CrcSpec { width: 16, poly: 0x1021, init: 0xFFFF, refin: false, refout: false, xorout: 0 }, 0x29B1),
    ("CRC-16/XMODEM", CrcSpec { width: 16, poly: 0x1021, init: 0, refin: false, refout: false, xorout: 0 }, 0x31C3),
    ("CRC-16/KERMIT", CrcSpec { width: 16, poly: 0x1021, init: 0, refin: true, refout: true, xorout: 0 }, 0x2189),
    ("CRC-16/MODBUS", CrcSpec { width: 16, poly: 0x8005, init: 0xFFFF, refin: true, refout: true, xorout: 0 }, 0x4B37),
    (
        "CRC-32/ISO-HDLC",
        CrcSpec { width: 32, poly: 0x04C1_1DB7, init: 0xFFFF_FFFF, refin: true, refout: true, xorout: 0xFFFF_FFFF },
        0xCBF4_3926,
    ),
    (
        "CRC-32/BZIP2",
        CrcSpec { width: 32, poly: 0x04C1_1DB7, init: 0xFFFF_FFFF, refin: false, refout: false, xorout: 0xFFFF_FFFF },
        0xFC89_1918,
    ),
    ("CRC-32/MPEG-2", CrcSpec { width: 32, poly: 0x04C1_1DB7, init: 0xFFFF_FFFF, refin: false, refout: false, xorout: 0 }, 0x0376_E6E7),
    (
        "CRC-32/ISCSI (CRC-32C)",
        CrcSpec { width: 32, poly: 0x1EDC_6F41, init: 0xFFFF_FFFF, refin: true, refout: true, xorout: 0xFFFF_FFFF },
        0xE306_9283,
    ),
];

impl CrcSpec {
    pub fn validate(&self) -> Result<(), String> {
        if !(8..=32).contains(&self.width) {
            return Err(format!("a CRC is 8 to 32 bits wide, not {}", self.width));
        }
        Ok(())
    }

    fn mask(&self) -> u32 {
        if self.width >= 32 { u32::MAX } else { (1u32 << self.width) - 1 }
    }

    /// Bytes the stored CRC takes: the width rounded up to whole bytes.
    pub fn bytes(&self) -> usize {
        (self.width as usize).div_ceil(8)
    }

    pub fn compute(&self, data: &[u8]) -> Result<u32, String> {
        self.validate()?;
        let w = self.width as u32;
        let mask = self.mask();
        // Work left-aligned in 32 bits so every width shares one loop.
        let shift = 32 - w;
        let poly = (self.poly & mask) << shift;
        let mut table = [0u32; 256];
        for (i, slot) in table.iter_mut().enumerate() {
            let mut r = (i as u32) << 24;
            for _ in 0..8 {
                r = if r & 0x8000_0000 != 0 { (r << 1) ^ poly } else { r << 1 };
            }
            *slot = r;
        }
        let mut reg = (self.init & mask) << shift;
        for &b in data {
            let b = if self.refin { b.reverse_bits() } else { b };
            reg = (reg << 8) ^ table[(((reg >> 24) as u8) ^ b) as usize];
        }
        let mut out = reg >> shift;
        if self.refout {
            out = out.reverse_bits() >> shift;
        }
        Ok((out ^ self.xorout) & mask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHECK: &[u8] = b"123456789";

    #[test]
    fn every_crc_preset_gives_the_catalogue_check_value() {
        for (name, spec, check) in CRC_PRESETS {
            assert_eq!(spec.compute(CHECK).unwrap(), *check, "{name}");
        }
    }

    #[test]
    fn odd_width_crcs_follow_the_catalogue_too() {
        // CRC-8/SMBUS and CRC-8/MAXIM-DOW, CRC-24/OPENPGP, CRC-31/PHILIPS.
        let smbus = CrcSpec { width: 8, poly: 0x07, init: 0, refin: false, refout: false, xorout: 0 };
        assert_eq!(smbus.compute(CHECK).unwrap(), 0xF4);
        let maxim = CrcSpec { width: 8, poly: 0x31, init: 0, refin: true, refout: true, xorout: 0 };
        assert_eq!(maxim.compute(CHECK).unwrap(), 0xA1);
        let openpgp = CrcSpec { width: 24, poly: 0x86_4CFB, init: 0xB7_04CE, refin: false, refout: false, xorout: 0 };
        assert_eq!(openpgp.compute(CHECK).unwrap(), 0x21_CF02);
        let philips = CrcSpec { width: 31, poly: 0x04C1_1DB7, init: 0x7FFF_FFFF, refin: false, refout: false, xorout: 0x7FFF_FFFF };
        assert_eq!(philips.compute(CHECK).unwrap(), 0x0CE9_E46C);
        assert_eq!(openpgp.bytes(), 3);
        assert!(CrcSpec { width: 7, ..smbus }.compute(CHECK).is_err());
    }

    #[test]
    fn sums_of_the_check_string() {
        // '1'..'9' are 0x31..0x39: 477 = 0x1DD.
        assert_eq!(SumSpec::new(1, 8, Complement::None, Order::Big).compute(CHECK).unwrap(), 0xDD);
        assert_eq!(SumSpec::new(1, 8, Complement::Ones, Order::Big).compute(CHECK).unwrap(), 0x22);
        assert_eq!(SumSpec::new(1, 8, Complement::Twos, Order::Big).compute(CHECK).unwrap(), 0x23);
        assert_eq!(SumSpec::new(1, 16, Complement::None, Order::Big).compute(CHECK).unwrap(), 0x01DD);
        assert_eq!(SumSpec::new(1, 32, Complement::Ones, Order::Big).compute(CHECK).unwrap(), 0xFFFF_FE22);
        // Words: "12345678" as 16-bit HiLo is 0x3132+0x3334+0x3536+0x3738 = 0xD0D4.
        let eight = &CHECK[..8];
        assert_eq!(SumSpec::new(2, 16, Complement::None, Order::Big).compute(eight).unwrap(), 0xD0D4);
        assert_eq!(SumSpec::new(2, 16, Complement::None, Order::Little).compute(eight).unwrap(), 0xD4D0);
        assert_eq!(SumSpec::new(2, 8, Complement::None, Order::Big).compute(eight).unwrap(), 0xD4, "kept to 8 bits");
        assert_eq!(SumSpec::new(4, 32, Complement::None, Order::Big).compute(eight).unwrap(), 0x3132_3334u32.wrapping_add(0x3536_3738));
        assert!(SumSpec::new(2, 16, Complement::None, Order::Big).compute(CHECK).is_err(), "nine bytes are not whole words");
        assert!(SumSpec::new(3, 16, Complement::None, Order::Big).compute(eight).is_err());
    }

    #[test]
    fn a_twos_complement_sum_makes_the_total_zero() {
        let spec = SumSpec::new(1, 8, Complement::Twos, Order::Big);
        let mut data = CHECK.to_vec();
        data.push(spec.compute(CHECK).unwrap() as u8);
        assert_eq!(SumSpec::new(1, 8, Complement::None, Order::Big).compute(&data).unwrap(), 0);
    }

    #[test]
    fn orders_read_and_write() {
        assert_eq!(Order::Big.read(&[0x12, 0x34]), 0x1234);
        assert_eq!(Order::Little.read(&[0x12, 0x34]), 0x3412);
        assert_eq!(Order::Big.write(0x1234_5678, 2), vec![0x56, 0x78]);
        assert_eq!(Order::Little.write(0x1234_5678, 4), vec![0x78, 0x56, 0x34, 0x12]);
        assert_eq!(Order::Little.write(0xAB, 1), vec![0xAB]);
    }
}
