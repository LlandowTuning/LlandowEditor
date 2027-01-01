//! Signs in a freshly read binary that the read went wrong. These only warn:
//! some files look like this for good reasons, and each message says so.

use std::fmt;

/// Below this many bytes there is too little to judge.
const MIN_LEN: usize = 256;
/// A file this large or larger is one value when at least this many bytes in
/// every thousand are the same.
const ONE_VALUE_PER_MILLE: u128 = 999;
/// The lowest address bit looked at (blocks of 256 bytes).
const FIRST_ADDRESS_BIT: u32 = 8;
/// Small files can hold a stuck data bit by chance or by design.
const DATA_LINE_LEN: usize = 64 * 1024;

/// One sign of a faulty read, with the figures that show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadSign {
    /// All, or all but a tiny part, of the file is `value`.
    OneValue { value: u8, count: usize, len: usize },
    /// The file is its first `block` bytes, `copies` times over.
    Repeated { copies: usize, block: usize },
    /// Flipping any of these address bits never changes the byte found.
    /// `in_copies`: seen inside each of the repeated copies.
    AddressBits { bits: Vec<u32>, in_copies: bool },
    /// These data bits are 0 (or 1, with `high`) in every byte.
    DataBits { mask: u8, high: bool },
}

/// Every sign found in `bytes`. Reads the file a bounded number of times: once
/// to count values, less than once for copies, and at most half of it for each
/// address bit, stopping at the first difference.
pub fn check(bytes: &[u8]) -> Vec<ReadSign> {
    let len = bytes.len();
    if len < MIN_LEN {
        return Vec::new();
    }
    let mut counts = [0usize; 256];
    for &b in bytes {
        counts[usize::from(b)] += 1;
    }
    let (value, &count) = counts.iter().enumerate().max_by_key(|&(_, n)| n).expect("256 counts");
    if count as u128 * 1000 >= len as u128 * ONE_VALUE_PER_MILLE {
        // Everything below would follow from this one.
        return vec![ReadSign::OneValue { value: value as u8, count, len }];
    }

    let mut signs = Vec::new();
    let mut block = len;
    while block.is_multiple_of(2) && block / 2 >= MIN_LEN && bytes[..block / 2] == bytes[block / 2..block] {
        block /= 2;
    }
    if block < len {
        signs.push(ReadSign::Repeated { copies: len / block, block });
    }

    // The top bit of the block would make its halves equal, which the loop above took.
    let bits: Vec<u32> = (FIRST_ADDRESS_BIT..usize::BITS - 1)
        .take_while(|&bit| (2usize << bit) <= block)
        .filter(|&bit| {
            let half = 1usize << bit;
            block.is_multiple_of(2 * half) && bytes[..block].chunks_exact(2 * half).all(|pair| pair[..half] == pair[half..])
        })
        .collect();
    if !bits.is_empty() {
        signs.push(ReadSign::AddressBits { bits, in_copies: block < len });
    }

    if len >= DATA_LINE_LEN {
        let present = || counts.iter().enumerate().filter(|&(_, &n)| n > 0).map(|(v, _)| v as u8);
        for (mask, high) in [(!present().fold(0, |all, v| all | v), false), (present().fold(0xFF, |all, v| all & v), true)] {
            if mask != 0 {
                signs.push(ReadSign::DataBits { mask, high });
            }
        }
    }
    signs
}

/// `0x80000` -> "512 KiB".
fn size(bytes: usize) -> String {
    if bytes >= 1 << 20 && bytes.is_multiple_of(1 << 20) {
        format!("{} MiB", bytes >> 20)
    } else if bytes >= 1024 && bytes.is_multiple_of(1024) {
        format!("{} KiB", bytes >> 10)
    } else {
        format!("{bytes} bytes")
    }
}

/// "a", "a and b", "a, b and c".
fn list(items: &[String]) -> String {
    match items {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => items.concat(),
    }
}

/// What was seen, then what it can mean.
impl fmt::Display for ReadSign {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const AGAIN: &str = "Check the connection and read it again.";
        match self {
            Self::OneValue { value, count, len } if count == len => {
                write!(
                    f,
                    "The whole file is the byte {value:02X} ({}). An erased chip or a failed read looks like this. {AGAIN}",
                    size(*len)
                )
            }
            Self::OneValue { value, count, len } => write!(
                f,
                "Nearly the whole file is the byte {value:02X}: {count} of {len} bytes. A failed or partial read looks like this. {AGAIN}"
            ),
            Self::Repeated { copies, block } => {
                if *copies == 2 {
                    write!(
                        f,
                        "The second half of this file is identical to the first (2 x {}). Some ECUs store two copies.",
                        size(*block)
                    )?;
                } else {
                    write!(f, "This file is the same {} block repeated {copies} times. Some ECUs store several copies.", size(*block))?;
                }
                f.write_str(" If this one does not, the read may be faulty: an address line may not have been connected.")
            }
            Self::AddressBits { bits, in_copies } => {
                let subject = if *in_copies { "each copy" } else { "the file" };
                let numbers = list(&bits.iter().map(u32::to_string).collect::<Vec<_>>());
                let sizes = list(&bits.iter().map(|&b| size(1 << b)).collect::<Vec<_>>());
                if bits.len() == 1 {
                    write!(
                        f,
                        "Address bit {numbers} makes no difference: {subject} is made of pairs of identical {sizes} blocks. \
                         The read may be faulty: an address line may be stuck or not connected."
                    )
                } else {
                    write!(
                        f,
                        "Address bits {numbers} make no difference: {subject} is made of pairs of identical blocks ({sizes}). \
                         The read may be faulty: address lines may be stuck or not connected."
                    )
                }
            }
            Self::DataBits { mask, high } => {
                let bits: Vec<String> = (0..8).filter(|b| mask & (1 << b) != 0).map(|b: u8| b.to_string()).collect();
                let (bit, is, line) = if bits.len() == 1 { ("bit", "is", "a data line") } else { ("bits", "are", "data lines") };
                let value = u8::from(*high);
                write!(f, "Data {bit} {} {is} {value} in every byte of this file.", list(&bits))?;
                if *high {
                    write!(f, " It can mean a faulty read: {line} may be stuck or not connected.")
                } else {
                    write!(f, " Text files are like this. In an ECU file it can mean a faulty read: {line} may be stuck or not connected.")
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
